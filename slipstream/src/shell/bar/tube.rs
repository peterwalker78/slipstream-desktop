//! The tube's bar: the bar's own picture shown as the face of a picture tube behind curved glass,
//! with faint streamlines of air flowing through it. The picture is drawn through one shader, so
//! the effect is the bar itself rather than a layer laid over it.
//!
//! The face: every other screen row is a dark gap between scanlines, closing up where the picture
//! is bright, as a brighter beam spreads wider; a faint grille of red, green and blue stripes runs
//! across it; anything lit glows softly into the glass round it; the dark glass carries a breath
//! of the primary colour; and the curved glass in front catches a soft reflection along its top,
//! lit from the left, and darkens a little towards its ends and edges. When the picture changes
//! (the clock ticks, a title changes), the old one fades out over a fraction of a second, its
//! green last, as a tube's phosphor does.
//!
//! The air: threads of light coming towards you down a tunnel whose far end is behind the clock,
//! in the bar's middle. They fan out from there to either end, close together and thin and faint
//! in the distance, wider apart, brighter and a little thicker as they come near, and puffs of
//! light travel along them outwards, slowly at first and faster as they come close. On the way
//! they part round each group of things on the bar (the apps button and the workspaces, a window's
//! title, the clock block, the status icons) as air does round a body in a wind tunnel, worked out
//! exactly for a flow past round bodies stretched to each one's width. The groups are found in
//! the bar's picture as it is painted, so the air never runs through text. Each thread is
//! laser-bright, with a white-hot core where a puff is and only a faint trace between. The glass
//! shows each a second time, faintly, a little below it, as a pane's back face does, and carries
//! their light out to its top and foot.
//!
//! What can be worked out once is, each time the picture is painted, into rows under it: the flow
//! (the stream function at every pixel, how fast it changes and whether the pixel is inside a
//! body), and a small map of the glow round lit things and how near each spot is to text. Each
//! frame then only reads them, adds the sway and the puffs, and skips the air altogether over
//! text. The air
//! is drawn ten times a second on the screen with the keyboard, and holds still on the others,
//! while the desktop is fading, with reduced motion, and in the power saver mode, so then it never
//! wakes the screen.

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

use std::f32::consts::{PI, TAU};

use crate::effects::shader::{self, Shaded, Values};

/// How often the air is drawn, a second.
pub const STEPS: f64 = 10.0;
/// The air's own clock starts again from zero after this many seconds, which every period of its
/// motion divides, so nothing jumps when it does, and a whole number of the glitching tube's
/// rounds of eight, so every glitch is still seen before any comes again; short enough that the
/// shader's numbers stay exact.
const WRAP: f64 = 900.0;
/// The longest step the air takes between two frames, so a stall doesn't throw it forward.
const STEP_MOST: f64 = 0.25;

/// How the comets of light come towards you: as on a tunnel's walls, their distance from the
/// middle grows by the same share every second, `SPEED`, so they set off slowly and speed up as
/// they come near (about 30 of the bar's units a second at the ends, three a step). Each thread
/// carries one each way at a time, setting off again `COMET_EVERY` of the logarithm of that
/// distance from `NEAREST` after the last, 112.5 seconds at that pace, each at its own moment, so
/// across the threads one sets off every eight seconds or so. A comet's tail reaches back `TAIL`
/// of that logarithm, and its head rises over `FRONT`.
const SPEED: f32 = 0.04;
const COMET_EVERY: f32 = 4.5;
const TAIL: f32 = 0.35;
const FRONT: f32 = 0.03;
const NEAREST: f32 = 40.0;
/// The threads close up towards the middle, where the tunnel's far end is: at a share of the way
/// out to either end they are that share of `SPACING` apart, and never less than `SPREAD_LEAST` of
/// it.
const SPREAD_LEAST: f32 = 0.05;
/// How long the streamlines' two slow sways take, seconds.
const SWAY_A: f32 = 18.0;
const SWAY_B: f32 = 30.0;
/// One streamline every `SPACING` of the stream function, which far from any body is that many of
/// the bar's units apart.
const SPACING: f32 = 6.5;
/// The bodies the air flows round are as tall as the workspace marker, and centred where it is.
const BODY_HALF: f32 = 13.0;
const BODY_Y: f32 = 19.5;
/// How far below a line the glass's back face shows it again, in the bar's units.
const GHOST: f32 = 2.5;
/// The threads either side of the middle that are drawn: those further out would be past the
/// glass's top and foot where they come nearest.
const LINES: f32 = 3.0;

/// How long the old picture's red, green and blue take to fade to about a third, seconds: green
/// phosphor lingers longest. After `AFTERGLOW_LONG` none of it shows.
pub(super) const AFTERGLOW: [f32; 3] = [0.064, 0.106, 0.072];
const AFTERGLOW_LONG: f64 = 0.6;
/// The age the shader is given when there is no old picture to fade.
const NO_AFTERGLOW: f32 = 1.0e4;

/// The flow is kept in its rows as the stream function, from `-STREAM_REACH` to `STREAM_REACH`, in
/// two bytes, and how fast it changes, up to `GRADIENT_MOST`, in one.
const STREAM_REACH: f32 = 40.0;
const GRADIENT_MOST: f32 = 4.0;

/// The map has one cell for this many screen pixels across, and this many down.
const MAP_X: f32 = 4.0;
const MAP_Y: f32 = 2.0;

/// The most bodies the air flows round.
pub const BODIES: usize = 8;
/// Things on the bar closer than this, in the bar's units, are one body.
const BODY_GAP: f32 = 30.0;
/// How bright a pixel has to be to count as something on the bar.
const INKED: f32 = 0.15;
/// Where a body is said to be when there isn't one: off the bar, where it changes nothing.
const NOWHERE: (f32, f32) = (-1.0e4, -1.0e4 + 1.0);

/// The bodies the air flows round, each its left and right ends in the bar's units, `NOWHERE`
/// where there are fewer than `BODIES`.
pub type Bodies = [(f32, f32); BODIES];

/// No bodies at all: for a bar that isn't a tube.
pub const NO_BODIES: Bodies = [NOWHERE; BODIES];

/// The groups of things on the bar in `pixmap`, painted at `f` screen pixels to a unit: runs of
/// columns with anything bright in them between the bar's top and foot, those closer than
/// `BODY_GAP` taken as one, and the nearest two joined until there are no more than `BODIES`.
pub fn bodies(pixmap: &Pixmap, f: f32) -> Bodies {
    let (w, h) = (pixmap.width() as usize, pixmap.height() as usize);
    let (top, foot) = ((5.0 * f) as usize, ((35.0 * f) as usize).min(h));
    let data = pixmap.data();
    let inked = |x: usize| {
        (top..foot).any(|y| {
            let p = &data[(y * w + x) * 4..][..3];
            let l = 0.2126 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.0722 * p[2] as f32;
            l > INKED * 255.0
        })
    };
    let gap = BODY_GAP * f;
    let mut runs: Vec<(f32, f32)> = Vec::new();
    for x in (0..w).filter(|&x| inked(x)) {
        let x = x as f32;
        match runs.last_mut() {
            Some(run) if x - run.1 <= gap => run.1 = x + 1.0,
            _ => runs.push((x, x + 1.0)),
        }
    }
    while runs.len() > BODIES {
        let nearest = (1..runs.len())
            .min_by(|&a, &b| (runs[a].0 - runs[a - 1].1).total_cmp(&(runs[b].0 - runs[b - 1].1)))
            .unwrap_or(1);
        runs[nearest - 1].1 = runs[nearest].1;
        runs.remove(nearest);
    }
    std::array::from_fn(|n| runs.get(n).map_or(NOWHERE, |&(a, b)| (a / f, b / f)))
}

/// The map's shader: for a cell, the glow lit things in the picture throw round it, a soft spread
/// of their light, and how near it is to text or an icon. Its numbers are in the bar's units
/// unless they say otherwise.
const MAP: &str = r#"#version 100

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
    vec3 glow = vec3(0.0);
    float weight = 0.0;
    float near = 0.0;
    // A soft spread, wider than tall as the bar is, of the light of everything bright.
    for (int j = -3; j <= 3; j++) {
        for (int i = -6; i <= 6; i++) {
            vec2 off = vec2(float(i) * 1.5, float(j) * 0.8);
            vec4 c = texture2D(tex, (px + off * frame.z) / frame.xy);
            float l = dot(c.rgb, vec3(0.2126, 0.7152, 0.0722));
            float w = exp(-off.x * off.x / 32.0 - off.y * off.y / 5.12);
            glow += c.rgb * clamp((l - 0.22) / 0.6, 0.0, 1.0) * w;
            weight += w;
            near = max(near, l * exp(-dot(off, off) / 9.0));
        }
    }
    gl_FragColor = vec4(glow / weight, near) * alpha;
#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        gl_FragColor = vec4(0.0, 0.2, 0.0, 0.2) + gl_FragColor * 0.8;
#endif
}
"#;

/// The flow's shader: at each screen pixel of the picture, the stream function of a steady flow
/// from left to right past the bodies, how fast it changes and whether the pixel is inside one,
/// packed into the bytes of the flow's rows. Its numbers are in the bar's units unless they say
/// otherwise.
const FLOW: &str = r#"
precision highp float;
varying vec2 v_coords;
uniform float alpha;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

// The picture's width and height in screen pixels, and screen pixels to one of the bar's units.
uniform vec3 frame;
// The bodies the air flows round, two to each, each its middle and half its width.
uniform vec4 bodies_a;
uniform vec4 bodies_b;
uniform vec4 bodies_c;
uniform vec4 bodies_d;

// A body with its middle at `x` and half its width `half_w`: what it adds to the stream function
// at `p`, for a steady flow past a round body stretched to its width; `inside` is set where `p` is
// within it.
float body(vec2 p, float x, float half_w, inout float inside) {
    float k = BODY_HALF / max(half_w, BODY_HALF);
    vec2 d = vec2((p.x - x) * k, p.y - BODY_Y);
    float a = BODY_HALF * 1.05;
    float r2 = max(dot(d, d), 1.0);
    inside = max(inside, step(r2, a * a));
    return -a * a * d.y / r2;
}

// The stream function at `p`: constant along each streamline.
float stream(vec2 p, inout float inside) {
    return p.y - BODY_Y
        + body(p, bodies_a.x, bodies_a.y, inside)
        + body(p, bodies_a.z, bodies_a.w, inside)
        + body(p, bodies_b.x, bodies_b.y, inside)
        + body(p, bodies_b.z, bodies_b.w, inside)
        + body(p, bodies_c.x, bodies_c.y, inside)
        + body(p, bodies_c.z, bodies_c.w, inside)
        + body(p, bodies_d.x, bodies_d.y, inside)
        + body(p, bodies_d.z, bodies_d.w, inside);
}

void main() {
    vec2 p = v_coords * frame.xy / frame.z;
    float inside = 0.0;
    float s = stream(p, inside);
    float ignore = 0.0;
    float gx = stream(p + vec2(1.0 / frame.z, 0.0), ignore) - s;
    float gy = stream(p + vec2(0.0, 1.0 / frame.z), ignore) - s;
    // How fast it changes a unit, and the stream function in two bytes.
    float g = length(vec2(gx, gy)) * frame.z;
    float v = clamp((s + STREAM_REACH) / (2.0 * STREAM_REACH), 0.0, 0.99999);
    float high = floor(v * 255.0) / 255.0;
    gl_FragColor = vec4(high, fract(v * 255.0), clamp(g / GRADIENT_MOST, 0.0, 1.0), inside);
#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        gl_FragColor = vec4(0.0, 0.2, 0.0, 0.2) + gl_FragColor * 0.8;
#endif
}
"#;

/// The bar's shader: the picture on the tube's face, its old picture fading, the glow from the
/// map, and the air. Its colours are premultiplied, and the light is added to them without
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
// the height of the texture holding the picture with the old picture and the map under it.
uniform vec4 frame;
// The air's clock in seconds, how strongly it shows, how long ago the picture changed, seconds,
// and which kind of tube it is: 0 with air, 1 with static and glitches.
uniform vec4 air;
// On the glitching tube: the glitch under way, 0 for none, how far through it is, from 0 to 1, the
// cycle it is in, and which step of the static.
uniform vec4 signal;
// On the glitching tube, a degauss after a change of workspace: how long ago it began, seconds
// (long ago for none), and where across the bar the marker landed, in its units.
uniform vec2 degauss;
// On the glitching tube, how the glitch under way moves the whole picture: how far up the
// vertical hold's slip has lifted it, in the bar's units, how much wider the swell makes it, as a
// share, and how far apart the slip has pulled its colours, from 0 to 1.
uniform vec3 shift;
uniform vec3 ring;

const float TWO_PI = 6.2831853;
const float PI = 3.1415927;

// The glitches, by their numbers on the other side.
const float WOBBLE = 1.0;
const float ROLL = 2.0;
const float SLIP = 3.0;
const float ECHO = 4.0;
const float COLOUR = 5.0;
const float SWELL = 6.0;
const float INTERFERENCE = 7.0;
const float DROPOUT = 8.0;

// A number from 0 to 1 that looks random, for `p`, worked out without the sine of a large number:
// a GPU works that out coarsely, and the grain then falls into diagonal stripes.
float noise(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

float luma(vec3 c) {
    return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

// `c` with its colour pushed further from grey, as laser light is.
vec3 vivid(vec3 c) {
    float grey = dot(c, vec3(0.3, 0.59, 0.11));
    return clamp(mix(vec3(grey), c, 1.6), 0.0, 1.0);
}

// The flow at screen pixel `px`, from its rows under the picture: the stream function, how fast
// it changes a screen pixel, and whether `px` is inside a body.
vec3 flow(vec2 px) {
    vec2 at = clamp(floor(px) + 0.5, vec2(0.5), frame.xy - 0.5);
    vec4 c = texture2D(tex, vec2(at.x, 2.0 * frame.y + at.y) / frame.xw);
    float s = (c.r * 255.0 + c.g) / 255.0 * 2.0 * STREAM_REACH - STREAM_REACH;
    return vec3(s, max(c.b * GRADIENT_MOST, 0.35) / frame.z, c.a);
}

// How far along the tunnel `x` along the bar is, from the far end in the bar's middle at 0 to
// either end of the bar at 1.
float near(float x) {
    float middle = 0.5 * frame.x / frame.z;
    return abs(x - middle) / middle;
}

// How brightly line `n` is lit at `x` along the bar at time `t`: by the comet travelling outwards
// along it on that side of the middle, speeding up as it comes near, a bright head with a soft
// tail behind it, and only a faint trace where there is none.
float puffs(float x, float n, float t) {
    float middle = 0.5 * frame.x / frame.z;
    float u = log(max(abs(x - middle), NEAREST) / NEAREST);
    // Each thread's comets each way set off at their own moment.
    float side = x < middle ? 0.0 : 1.0;
    float own = fract(sin(n * 12.9898 + side * 78.233) * 43758.5453);
    float head = mod(SPEED * t + own * COMET_EVERY, COMET_EVERY);
    float behind = head - u;
    float comet = behind >= 0.0 ? exp(-behind / TAIL) : exp(behind / FRONT);
    return 0.035 + 0.965 * comet;
}

// The slow sway of the streamlines at `x`, in the stream function's units.
float sway(float x, float t) {
    return 0.6 * sin(TWO_PI * t / SWAY_A + x / 340.0) + 0.3 * sin(TWO_PI * t / SWAY_B - x / 610.0);
}

// The line nearest screen pixel `px`, with the streamlines swayed by `swayed` there and drawn
// `spread` of their spacing apart: its number, and how far off it is in screen pixels. Far off
// inside a body, and past the outermost line drawn.
vec2 nearest(vec2 px, float swayed, float spread) {
    vec3 here = flow(px);
    if (here.z > 0.5) return vec2(0.0, 1.0e3);
    float q = (here.x / spread + swayed) / SPACING;
    float n = floor(q + 0.5);
    if (abs(n) > LINES) return vec2(0.0, 1.0e3);
    return vec2(n, abs(q - n) * SPACING * spread / here.y);
}

// A streamline's light at screen pixel `px`, `x` along the bar, with the streamlines swayed by
// `swayed` there and drawn `spread` of their spacing apart: a thin thread in `colour` with a
// white-hot core where a puff is, and a soft halo, `thick` as wide as it is at the bar's ends.
// Past 3.5 of its widths the halo is under a fortieth of the thread, so nothing is worked out
// there.
vec3 streams(vec2 px, float x, float swayed, float spread, float thick, vec3 colour, float t) {
    vec2 line = nearest(px, swayed, spread);
    float d = line.y / thick;
    if (d > 3.5) return vec3(0.0);
    float lit = puffs(x, line.x, t);
    float d2 = d * d;
    float core = exp(-d2 / 0.2);
    float thread = exp(-d2 / 0.8);
    float halo = exp(-d2 / 9.0);
    return (colour * (0.55 * thread + 0.1 * halo) + vec3(0.6) * core * smoothstep(0.35, 0.9, lit)) * lit;
}

void main() {
    float f = frame.z;
    vec2 px = v_coords * frame.xw;
    vec2 p = px / f;
    float wide = frame.x / f;
    float t = air.x;
    vec2 uv = v_coords;
    bool glitching = air.w > 0.5;
    // The glitch under way, how far through it is, and how strongly it shows: rising and falling
    // smoothly over its length. Only the glitch under way is worked out.
    float glitch = glitching ? signal.x : 0.0;
    float through = signal.y;
    float rise = sin(PI * through);
    float swells = rise * rise;
    // When the horizontal sync wobbles, the picture sways sideways in a smooth wave down the bar,
    // up to `SYNC_REACH` units, and a few rows jitter on their own.
    float sync = glitch == WOBBLE ? swells : 0.0;
    if (sync > 0.0) {
        float wave = SYNC_WAVE_MAIN * sin(p.y * SYNC_WAVE_MAIN_ROWS + t * SYNC_WAVE_MAIN_SPEED)
            + (1.0 - SYNC_WAVE_MAIN) * sin(p.y * SYNC_WAVE_SIDE_ROWS - t * SYNC_WAVE_SIDE_SPEED);
        float row = floor(px.y / 2.0);
        float jitter = step(0.92, noise(vec2(row, signal.z + floor(t * 30.0))))
            * (noise(vec2(row + 7.0, signal.z)) - 0.5) * 3.0;
        uv.x -= sync * (wave * SYNC_REACH + jitter) * f / frame.x;
    }
    // A degauss thumps the picture into a quick shudder that settles as the coil's field dies.
    float coil = 0.0;
    if (glitching && degauss.x < DEGAUSS_LONG) {
        float k = degauss.x / DEGAUSS_LONG;
        coil = smoothstep(0.0, DEGAUSS_ONSET, degauss.x) * (1.0 - k) * (1.0 - k);
        uv.x += coil * sin(degauss.x * DEGAUSS_RATE) * DEGAUSS_SHAKE * f / frame.x;
    }
    // When the vertical hold slips, the picture is lifted, wrapping round with the dark gap
    // between one frame and the next showing where one ends and the next begins.
    float gap_between = 0.0;
    if (shift.x != 0.0) {
        float whole = frame.y + SLIP_GAP * f;
        float y = mod(px.y + shift.x * f, whole);
        gap_between = step(frame.y, y);
        uv.y = min(y, frame.y - 0.5) / frame.w;
    }
    // When the high voltage sags, the picture swells wider from the middle with a thump and
    // settles back.
    float thump = shift.y / SWELL_GROW;
    if (shift.y > 0.0) {
        uv.x = 0.5 + (uv.x - 0.5) / (1.0 + shift.y);
    }

    // The picture, and the old one fading behind it, the phosphor's green last.
    vec4 now = texture2D(tex, uv);
#if defined(NO_ALPHA)
    now = vec4(now.rgb, 1.0);
#endif
    // On the glitching tube the three colours' beams land a little apart towards the bar's ends,
    // as a tube's convergence drifts, red outwards and blue inwards, further while it wobbles, and
    // right across the bar as the slip pulls them apart.
    if (glitching) {
        float out_from = (p.x - 0.5 * wide) / (0.5 * wide);
        float apart = (CONVERGE * out_from * abs(out_from) * (1.0 + 1.5 * sync)
            + SLIP_SPLIT * shift.z) * f / frame.x;
        now.r = texture2D(tex, uv - vec2(apart, 0.0)).r;
        now.b = texture2D(tex, uv + vec2(apart, 0.0)).b;
    }
    // The glass stays where it is while the picture slips through it.
    if (shift.x != 0.0) {
        now.a = texture2D(tex, v_coords).a;
    }
    vec3 phosphor = now.rgb;
    // Only in the moment after the picture changes is there an old one to read.
    if (air.z < AFTERGLOW_LONG) {
        vec3 old = texture2D(tex, vec2(uv.x, (px.y + frame.y) / frame.w)).rgb;
        vec3 kept = exp(-air.z / vec3(AFTERGLOW_R, AFTERGLOW_G, AFTERGLOW_B));
        phosphor = max(now.rgb, old * kept);
    }
    // A reflected signal, arriving a moment late, shows a faint echo of the picture behind it,
    // drifting a little further behind as it fades.
    if (glitch == ECHO) {
        float behind = ECHO_REACH * (0.7 + 0.3 * through) * f / frame.x;
        vec3 echo = texture2D(tex, uv - vec2(behind, 0.0)).rgb;
        phosphor = max(phosphor, echo * ECHO_LIGHT * swells);
    }
    // When the colour's phase slips, every hue turns one way or the other and the picture takes
    // a green or magenta cast, as a set does when it loses the colour burst.
    vec3 wrong = vec3(1.0);
    if (glitch == COLOUR) {
        float way = mod(signal.z, 2.0) > 0.5 ? 1.0 : -1.0;
        float turn = way * HUE_TURN * swells;
        float y = dot(phosphor, vec3(0.299, 0.587, 0.114));
        float i = dot(phosphor, vec3(0.596, -0.274, -0.322));
        float q = dot(phosphor, vec3(0.211, -0.523, 0.312));
        float c = cos(turn);
        float s = sin(turn);
        vec2 iq = vec2(i * c - q * s, i * s + q * c);
        phosphor = max(y + vec3(dot(iq, vec2(0.956, 0.621)), dot(iq, vec2(-0.272, -0.647)),
            dot(iq, vec2(-1.106, 1.703))), 0.0);
        wrong = mix(vec3(1.0), way > 0.0 ? vec3(0.7, 1.25, 0.75) : vec3(1.2, 0.7, 1.2), CAST * swells);
        phosphor *= wrong;
    }
    phosphor *= (1.0 + SWELL_LIGHT * thump) * (1.0 - gap_between);
    float l = luma(phosphor);

    // The map's cell for this pixel: the glow round lit things, and how near text is. It goes
    // where the picture goes when a glitch moves it.
    vec2 cells = ceil(frame.xy / vec2(MAP_X, MAP_Y));
    vec2 cell = clamp(uv * frame.xw / vec2(MAP_X, MAP_Y), vec2(0.5), cells - 0.5);
    vec4 map = texture2D(tex, vec2(cell.x, 3.0 * frame.y + cell.y) / frame.xw) * (1.0 - gap_between);

    // Scanlines: every other screen row a dark gap, closing up where the beam is bright.
    float gap = mod(floor(px.y), 2.0) > 0.5 ? 0.5 + 0.5 * min(1.0, l * 1.8) : 1.0;
    // The grille: red, green and blue stripes a screen pixel each.
    float stripe = mod(floor(px.x), 3.0);
    vec3 grille = mix(vec3(0.84), vec3(1.0),
        vec3(step(stripe, 0.5), step(abs(stripe - 1.0), 0.5), step(1.5, stripe)));
    // The curved glass: darker towards its foot and top, and towards its ends.
    float across = (p.y - 20.0) / 20.0;
    float face = 1.0 - 0.3 * across * across * across * across;
    float ends = min(1.0, min(p.x, wide - p.x) / (0.06 * wide));
    float vignette = 0.8 + 0.2 * ends;
    // Its reflection along the top, lit from the left, and a bright rim at the very top.
    float high = (p.y - 6.0) / 4.5;
    float sheen = px.y < 1.0 ? 0.1 : 0.085 * exp(-high * high);
    sheen *= (1.0 - 0.65 * p.x / wide) * (0.4 + 0.6 * ends);

    // The air, kept off text and icons, and fainter in the distance; seen again faintly off the
    // glass's back face, and carried out to its top and foot.
    vec3 light = vec3(0.0);
    // Over text and icons none of it shows, so none of it is worked out.
    float clear = (1.0 - smoothstep(0.12, 0.35, map.a)) * (1.0 - smoothstep(0.08, 0.2, l));
    if (!glitching && air.y > 0.0 && clear > 0.0) {
        // Worked out once for the pixel: the same along the bar for it and its reflection. In the
        // distance the threads close up, thin and faint; near, they are wide apart and bright.
        float swayed = sway(p.x, t);
        vec3 colour = vivid(ring);
        float coming = near(p.x);
        float spread = max(coming, SPREAD_LEAST);
        float thick = 0.6 + 0.4 * coming;
        if (p.y > 1.5 && p.y < 38.5) {
            float ghost = floor(GHOST * f + 0.5);
            light = streams(px, p.x, swayed, spread, thick, colour, t)
                + 0.18 * streams(px - vec2(0.0, ghost), p.x, swayed, spread, thick, colour, t);
            light *= clear;
        }
        if (px.y < 1.0 || px.y > frame.y - 1.0) {
            vec3 inner = flow(vec2(px.x, (px.y < 1.0 ? 3.25 : 36.75) * f));
            float n = floor((inner.x / spread + swayed) / SPACING + 0.5);
            light += colour * 0.3 * puffs(p.x, n, t) * (1.0 - inner.z);
        }
        light *= air.y * (0.15 + 0.85 * smoothstep(0.0, 1.0, coming)) * (0.6 + 0.4 * ends);
    }

    // The degauss's colour: patches of the wrong colour swirl out from where the marker landed as
    // the coil's field sweeps the tube's mask, spreading as they fade, in every colour at once.
    if (coil > 0.0) {
        vec2 d = vec2((p.x - degauss.y) / 90.0, (p.y - 20.0) / 20.0);
        float r = length(d);
        float a = atan(d.y, d.x);
        float swirl = sin(2.0 * a + 3.0 * r - 14.0 * degauss.x)
            + 0.5 * sin(5.0 * a - 2.0 * r + 9.0 * degauss.x);
        vec3 hue = 0.5 + 0.5 * cos(TWO_PI * (0.25 * swirl + 0.2 * r + vec3(0.0, 0.33, 0.67)));
        float reach = exp(-r * r / (1.0 + 30.0 * degauss.x / DEGAUSS_LONG));
        float amount = coil * reach;
        phosphor = mix(phosphor, phosphor * (0.35 + 1.3 * hue), 0.8 * amount);
        light += hue * DEGAUSS_GLOW * amount * (1.0 - l);
    }
    // The glitching tube's signal: faint static that gathers towards the glass's edges and ends,
    // the barest flicker, a little more while the sync wobbles, and the glitches that show as
    // light: the snow of a dropout, the glow of the refresh rolling through, interference.
    if (glitching) {
        float edge = max(1.0 - ends, across * across * across * across);
        float lost = glitch == DROPOUT ? swells : 0.0;
        // While the signal is lost the snow changes every frame, not every step of the static.
        float grain = signal.w + (lost > 0.0 ? floor(t * 40.0) : 0.0);
        float snow = noise(floor(px) + grain * vec2(7.0, 13.0)) - 0.5;
        phosphor *= 1.0 - DROPOUT_DIM * lost;
        light += vec3(snow * (STATIC * (0.25 + 0.75 * edge) * (1.0 - l) + DROPOUT_SNOW * lost) * air.y);
        phosphor *= 1.0 - (FLICKER + 2.0 * FLICKER * sync) * noise(vec2(signal.w, 5.0));
        if (glitch == ROLL) {
            float roll = (p.y - mix(ROLL_FROM, ROLL_TO, through)) / ROLL_WIDTH;
            float glow = exp(-roll * roll);
            phosphor *= 1.0 + 0.6 * glow * ROLL_LIGHT / max(l, 0.05) * l;
            light += vec3(0.85, 1.0, 1.0) * glow * ROLL_LIGHT * (1.0 - l);
        }
        // Interference: fine bars leaning one way and then the other in bands down the bar,
        // drifting across it, stronger where a broad slow beat passes.
        if (glitch == INTERFERENCE) {
            float lean = mod(floor(p.y / HERRING_BAND), 2.0) > 0.5 ? 1.0 : -1.0;
            float bars = 0.5 + 0.5 * cos(TWO_PI * fract((p.x + lean * 1.5 * p.y) / HERRING - 6.0 * through));
            float beat = 0.5 + 0.5 * cos(TWO_PI * fract(p.x / 260.0 - 1.5 * through));
            float amount = swells * (0.4 + 0.6 * beat) * bars;
            phosphor *= 1.0 - INTERFERENCE_DIM * amount;
            light += vec3(INTERFERENCE_LIGHT * amount * (1.0 - l));
        }
        light *= wrong * (1.0 - gap_between);
    }
    vec3 tint_glass = ring * 0.055 * (1.0 - l);
    vec3 face_light = (phosphor + (tint_glass + light) * now.a) * grille * gap * face * vignette;
    vec3 shown = face_light + map.rgb * now.a + sheen * now.a;
    vec4 color = vec4(min(shown, vec3(1.0)), now.a) * alpha;
#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif
    gl_FragColor = color;
}
"#;

/// Mark the tube's programs in a renderer's keeping.
struct Program;
struct MapProgram;
struct FlowProgram;

/// The shaders with the numbers they share with this side.
fn source() -> String {
    shader::with_constants(
        SHADER,
        &[
            ("SPEED", &SPEED),
            ("NEAREST", &NEAREST),
            ("SPREAD_LEAST", &SPREAD_LEAST),
            ("LINES", &LINES),
            ("COMET_EVERY", &COMET_EVERY),
            ("TAIL", &TAIL),
            ("FRONT", &FRONT),
            ("SWAY_A", &SWAY_A),
            ("SWAY_B", &SWAY_B),
            ("SPACING", &SPACING),
            ("GHOST", &GHOST),
            ("AFTERGLOW_R", &AFTERGLOW[0]),
            ("AFTERGLOW_G", &AFTERGLOW[1]),
            ("AFTERGLOW_B", &AFTERGLOW[2]),
            ("AFTERGLOW_LONG", &(AFTERGLOW_LONG as f32)),
            ("SYNC_REACH", &SYNC_REACH),
            ("SYNC_WAVE_MAIN", &SYNC_WAVE_MAIN),
            ("SYNC_WAVE_MAIN_ROWS", &SYNC_WAVE_MAIN_ROWS),
            ("SYNC_WAVE_MAIN_SPEED", &SYNC_WAVE_MAIN_SPEED),
            ("SYNC_WAVE_SIDE_ROWS", &SYNC_WAVE_SIDE_ROWS),
            ("SYNC_WAVE_SIDE_SPEED", &SYNC_WAVE_SIDE_SPEED),
            ("DEGAUSS_RATE", &DEGAUSS_RATE),
            ("DEGAUSS_ONSET", &DEGAUSS_ONSET),
            ("CONVERGE", &CONVERGE),
            ("ROLL_WIDTH", &ROLL_WIDTH),
            ("ROLL_LIGHT", &ROLL_LIGHT),
            ("ROLL_FROM", &ROLL_FROM),
            ("ROLL_TO", &ROLL_TO),
            ("SLIP_GAP", &SLIP_GAP),
            ("SLIP_SPLIT", &SLIP_SPLIT),
            ("ECHO_REACH", &ECHO_REACH),
            ("ECHO_LIGHT", &ECHO_LIGHT),
            ("HUE_TURN", &HUE_TURN),
            ("CAST", &CAST),
            ("SWELL_GROW", &SWELL_GROW),
            ("SWELL_LIGHT", &SWELL_LIGHT),
            ("HERRING", &HERRING),
            ("HERRING_BAND", &HERRING_BAND),
            ("INTERFERENCE_DIM", &INTERFERENCE_DIM),
            ("INTERFERENCE_LIGHT", &INTERFERENCE_LIGHT),
            ("DROPOUT_DIM", &DROPOUT_DIM),
            ("DROPOUT_SNOW", &DROPOUT_SNOW),
            ("STATIC", &STATIC),
            ("FLICKER", &FLICKER),
            ("DEGAUSS_LONG", &(DEGAUSS_LONG as f32)),
            ("DEGAUSS_SHAKE", &DEGAUSS_SHAKE),
            ("DEGAUSS_GLOW", &DEGAUSS_GLOW),
            ("MAP_X", &MAP_X),
            ("MAP_Y", &MAP_Y),
            ("STREAM_REACH", &STREAM_REACH),
            ("GRADIENT_MOST", &GRADIENT_MOST),
        ],
    )
}

fn flow_source() -> String {
    shader::with_constants(
        FLOW,
        &[
            ("BODY_HALF", &BODY_HALF),
            ("BODY_Y", &BODY_Y),
            ("STREAM_REACH", &STREAM_REACH),
            ("GRADIENT_MOST", &GRADIENT_MOST),
        ],
    )
}

/// The bar's shader's numbers, all plain values.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Uniforms {
    frame: [f32; 4],
    air: [f32; 4],
    signal: [f32; 4],
    degauss: [f32; 2],
    shift: [f32; 3],
    ring: [f32; 3],
}

impl shader::Uniforms for Uniforms {
    fn values(&self) -> Values {
        Values::default()
            .with("frame", self.frame)
            .with("air", self.air)
            .with("signal", self.signal)
            .with("degauss", self.degauss)
            .with("shift", self.shift)
            .with("ring", self.ring)
    }
}

/// The flow's shader's numbers: the picture's size and screen pixels to a unit, and the bodies,
/// two to each, each its middle and half its width.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct FlowUniforms {
    frame: [f32; 3],
    bodies_a: [f32; 4],
    bodies_b: [f32; 4],
    bodies_c: [f32; 4],
    bodies_d: [f32; 4],
}

impl shader::Uniforms for FlowUniforms {
    fn values(&self) -> Values {
        Values::default()
            .with("frame", self.frame)
            .with("bodies_a", self.bodies_a)
            .with("bodies_b", self.bodies_b)
            .with("bodies_c", self.bodies_c)
            .with("bodies_d", self.bodies_d)
    }
}

impl FlowUniforms {
    fn new(size: Size<i32, Physical>, f: f32, bodies: &Bodies) -> Self {
        let pair = |n: usize| {
            let [(a, b), (c, d)] = [bodies[2 * n], bodies[2 * n + 1]];
            [(a + b) / 2.0, (b - a) / 2.0, (c + d) / 2.0, (d - c) / 2.0]
        };
        Self {
            frame: [size.w as f32, size.h as f32, f],
            bodies_a: pair(0),
            bodies_b: pair(1),
            bodies_c: pair(2),
            bodies_d: pair(3),
        }
    }
}

/// The map's shader's numbers: the picture's size and screen pixels to a unit.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct MapUniforms {
    frame: [f32; 3],
}

impl shader::Uniforms for MapUniforms {
    fn values(&self) -> Values {
        Values::default().with("frame", self.frame)
    }
}

/// One screen's air: its own clock, held to ten steps a second.
#[derive(Debug)]
pub struct Air {
    /// The air's clock, in seconds.
    t: f64,
    /// When it was last moved on, by the animation clock.
    last: Option<f64>,
    /// The step of a tenth of a second last drawn, and the clock as it was drawn then.
    held: (i64, f64),
}

impl Default for Air {
    fn default() -> Self {
        Self::starting_at(0.0)
    }
}

impl Air {
    fn starting_at(t: f64) -> Self {
        Self {
            t,
            last: None,
            held: (i64::MIN, t),
        }
    }

    /// Moves the clock on to `now`, if it `moves`. Says the time to draw at: `now`'s own while
    /// it's `smooth`, and otherwise as it was at the last tenth of a second, so the screen is
    /// woken only that often. Standing still, the time holds.
    fn advance(&mut self, now: f64, moves: bool, smooth: bool) -> f64 {
        if moves && let Some(last) = self.last {
            self.t = (self.t + (now - last).clamp(0.0, STEP_MOST)) % WRAP;
        }
        self.last = Some(now);
        let step = (now * STEPS).floor() as i64;
        if !moves || smooth || step != self.held.0 {
            self.held = (step, self.t);
        }
        self.held.1
    }
}

/// A picture uploaded, and its size in screen pixels.
struct Picture {
    texture: GlesTexture,
    size: Size<i32, Physical>,
}

/// The texture the bar is drawn from: the picture, the old picture under it, the flow under that,
/// and the map under that.
struct Atlas {
    texture: GlesTexture,
    /// The picture's size, which it was made for.
    size: Size<i32, Physical>,
    /// The bodies its flow was worked out for, once the pictures, the flow and the map are in it.
    filled: Option<Bodies>,
}

impl Atlas {
    /// The map's size in cells for a picture `size` screen pixels.
    fn cells(size: Size<i32, Physical>) -> Size<i32, Physical> {
        (
            (size.w as f32 / MAP_X).ceil() as i32,
            (size.h as f32 / MAP_Y).ceil() as i32,
        )
            .into()
    }

    /// The texture's whole size for a picture `size` screen pixels.
    fn whole(size: Size<i32, Physical>) -> Size<i32, Physical> {
        (size.w, 3 * size.h + Self::cells(size).h).into()
    }
}

/// One screen's tube: the picture on it, the one before while that fades, its air, and its element
/// kept from frame to frame.
#[derive(Default)]
pub struct Tube {
    picture: Option<Picture>,
    old: Option<Picture>,
    /// When the picture last changed, on the animation clock.
    changed: Option<f64>,
    atlas: Option<Atlas>,
    air: Air,
    /// The glitching tube's degauss: asked for at a point across the bar, in its units, and then
    /// when it began, on the animation clock.
    degauss: Degauss,
    kept: shader::Kept,
    /// The glitch it was last drawn with, for what is drawn over it to follow.
    glitched: Glitched,
}

/// The glitch a tube was last drawn with: its signal at the air's time `t`, how it moved the whole
/// picture, and the picture's width in the bar's units.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Glitched {
    signal: [f32; 4],
    t: f32,
    shift: [f32; 3],
    wide: f32,
    /// A degauss's seconds so far, while one runs.
    degauss: Option<f32>,
}

/// A degauss, asked for and then running.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Degauss {
    #[default]
    None,
    Asked(f32),
    Since(f64, f32),
}

/// Which tube: one with air coming towards you through it, or one with static and glitches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Air,
    Glitch,
}

/// The glitching tube's signal, after a monitor's: its static, as strong as `STATIC` at the
/// glass's edges and a quarter of that in the middle, and a flicker that dims it by up to
/// `FLICKER`, a tenth of a second at a time.
const STATIC: f32 = 0.06;
const FLICKER: f32 = 0.025;
/// How far apart the red and blue beams land at the bar's ends, in its units.
const CONVERGE: f32 = 1.0;
/// One glitch in each `GLITCH_CYCLE` seconds, at a moment of it worked out from its number, so
/// they come seven or eight seconds apart on average, never on a beat, and at least
/// `GLITCH_GAP_LEAST` apart.
const GLITCH_CYCLE: f64 = 7.5;
const GLITCH_GAP_LEAST: f64 = 1.0;
/// The glow of the picture's refresh rolling down through the bar at `ROLL_SPEED` units a second,
/// `ROLL_WIDTH` units soft, lifting the glass by `ROLL_LIGHT`, from `ROLL_FROM` above the bar's
/// top to `ROLL_TO` below its foot, in its units.
const ROLL_SPEED: f64 = 55.0;
const ROLL_WIDTH: f32 = 5.0;
const ROLL_LIGHT: f32 = 0.06;
const ROLL_FROM: f32 = -15.0;
const ROLL_TO: f32 = 55.0;
/// The horizontal sync's wobble sways the picture up to `SYNC_REACH` units, in a wave down the bar
/// made of two: a main one, `SYNC_WAVE_MAIN` of the reach, so many radians a unit down the bar and
/// a second along, and a slower one the other way with the rest.
const SYNC_REACH: f32 = 3.5;
const SYNC_WAVE_MAIN: f32 = 0.65;
const SYNC_WAVE_MAIN_ROWS: f32 = 0.45;
const SYNC_WAVE_MAIN_SPEED: f32 = 23.0;
const SYNC_WAVE_SIDE_ROWS: f32 = 0.13;
const SYNC_WAVE_SIDE_SPEED: f32 = 9.0;
/// How fast a degauss's shudder shakes, radians a second, and how long it takes to hit, seconds.
const DEGAUSS_RATE: f32 = 55.0;
const DEGAUSS_ONSET: f32 = 0.05;
/// The vertical hold's slip: how far up the picture creeps, as a share of its height; how far
/// through the slip it gets there, its colours start pulling apart, and the hold catches it; the
/// dark gap between one frame and the next, how far the picture flutters while it creeps and how
/// far apart the red and blue beams are pulled, all in the bar's units.
const SLIP_REACH: f32 = 0.5;
const SLIP_HELD: f32 = 0.72;
const SLIP_CATCH: f32 = 0.86;
const SLIP_GAP: f32 = 6.0;
const SLIP_FLUTTER: f32 = 0.6;
const SLIP_SPLIT: f32 = 3.0;
/// How the slip creeps: it hesitates by up to this share of its height, so many times on the way
/// up, at a point that moves along by this much of a turn each cycle; flutters this fast, radians
/// a second; and once caught it settles this quickly, overshooting at this rate, its colours
/// rejoining over this share of the way back.
const SLIP_HESITATE: f32 = 0.08;
const SLIP_HESITATIONS: f32 = 2.0;
const SLIP_HESITATE_SHIFT: f32 = 0.37;
const SLIP_FLUTTER_RATE: f64 = 70.0;
const SLIP_SETTLE: f32 = 6.0;
const SLIP_OVERSHOOT: f32 = 10.0;
const SLIP_REJOIN: f32 = 0.3;
/// The echo of a reflected signal: how far behind the picture it lands, in the bar's units, and
/// how bright it is.
const ECHO_REACH: f32 = 7.0;
const ECHO_LIGHT: f32 = 0.45;
/// The colour's phase slipping: how far every hue turns, radians, and how strongly the picture
/// takes the wrong colour's cast.
const HUE_TURN: f32 = 1.7;
const CAST: f32 = 0.45;
/// The high voltage sagging under a load: how much wider the picture swells, and how much
/// brighter it flares.
const SWELL_GROW: f32 = 0.015;
const SWELL_LIGHT: f32 = 0.3;
/// How far through a swell it has thumped out to its widest.
const SWELL_HIT: f32 = 0.12;
/// Interference from a nearby transmitter: fine bars `HERRING` units apart, leaning one way and
/// the other in bands `HERRING_BAND` units tall, darkening the picture by up to
/// `INTERFERENCE_DIM` and lighting the glass by up to `INTERFERENCE_LIGHT`.
const HERRING: f32 = 5.0;
const HERRING_BAND: f32 = 5.0;
const INTERFERENCE_DIM: f32 = 0.35;
const INTERFERENCE_LIGHT: f32 = 0.16;
/// The signal dropping out: how much the picture dims, and how strong the snow in its place is.
const DROPOUT_DIM: f32 = 0.75;
const DROPOUT_SNOW: f32 = 0.55;
/// A degauss when the workspace changes: how long it lasts, seconds, how far its shudder shakes
/// the picture, in the bar's units, and how much colour it throws onto the dark glass.
const DEGAUSS_LONG: f64 = 0.9;
const DEGAUSS_SHAKE: f32 = 1.2;
const DEGAUSS_GLOW: f32 = 0.06;
/// How long ago the degauss is said to have begun when there is none.
const NO_DEGAUSS: f32 = 1.0e4;

/// The glitches a monitor's picture suffers, each as the shader knows it by its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Glitch {
    /// The horizontal sync wobbles: the picture sways sideways in a smooth wave down the bar,
    /// and a few rows jitter on their own.
    Wobble = 1,
    /// A soft glow rolls down through the bar as the picture's refresh passes.
    Roll,
    /// The vertical hold slips: the picture creeps up half its height, the dark gap between
    /// frames creeping into it, its colours pull apart, and the hold catches it and it snaps back.
    Slip,
    /// A reflected signal arrives a moment late: a faint echo of the picture beside it.
    Echo,
    /// The colour's phase slips: every hue turns, and the picture takes a green or magenta cast.
    Colour,
    /// The high voltage sags: the picture swells wider and flares, then settles.
    Swell,
    /// Interference: fine leaning bars drift across the picture.
    Interference,
    /// The signal drops out for a moment: the picture dims and snow fills it.
    Dropout,
}

impl Glitch {
    const ALL: [Self; 8] = [
        Self::Wobble,
        Self::Roll,
        Self::Slip,
        Self::Echo,
        Self::Colour,
        Self::Swell,
        Self::Interference,
        Self::Dropout,
    ];

    /// How long it lasts, seconds.
    fn long(self) -> f64 {
        match self {
            Self::Wobble => 0.8,
            Self::Roll => f64::from(ROLL_TO - ROLL_FROM) / ROLL_SPEED,
            Self::Slip => 3.0,
            Self::Echo => 1.4,
            Self::Colour => 1.0,
            Self::Swell => 0.5,
            Self::Interference => 1.6,
            Self::Dropout => 0.3,
        }
    }

    /// The glitches of round `round` of the cycles, each in a cycle of its own, in an order
    /// shuffled from the round's number, so every one is seen before any comes again.
    fn round(round: u64) -> [Self; 8] {
        use crate::effects::fx::tube_hash;
        let mut bag = Self::ALL;
        for i in (1..bag.len()).rev() {
            let j = (tube_hash(round, 20 + i as u64) * (i + 1) as f32) as usize;
            bag.swap(i, j.min(i));
        }
        bag
    }

    /// The glitch of cycle `cycle`, never the one just before it, even across two rounds.
    fn of(cycle: u64) -> Self {
        let len = Self::ALL.len() as u64;
        let (round, slot) = (cycle / len, (cycle % len) as usize);
        let mut bag = Self::round(round);
        if round > 0 && bag[0] == Self::round(round - 1)[bag.len() - 1] {
            bag.swap(0, 1);
        }
        bag[slot]
    }
}

/// The glitching tube's signal at the air's time `t`: the glitch under way, 0 for none, how far
/// through it is, from 0 to 1, the cycle's number and which step of the static.
fn signal(t: f64) -> [f32; 4] {
    use crate::effects::fx::tube_hash;
    let n = (t / GLITCH_CYCLE).floor();
    let cycle = n as u64;
    let step = ((t * STEPS).floor() as u64 % 997) as f32;
    let glitch = Glitch::of(cycle);
    let long = glitch.long();
    let start = n * GLITCH_CYCLE
        + (GLITCH_CYCLE - long - GLITCH_GAP_LEAST) * f64::from(tube_hash(cycle, 13));
    let since = (t - start) / long;
    if (0.0..1.0).contains(&since) {
        [f32::from(glitch as u8), since as f32, n as f32, step]
    } else {
        [0.0, 0.0, n as f32, step]
    }
}

/// The signal the tube of `kind` shows at the air's time `t`: none on the tube with air, and on
/// the glitching tube, holding still when it doesn't `move`, the quiet between glitches, never
/// part-way through one.
fn shown_signal(kind: Kind, moves: bool, t: f64) -> [f32; 4] {
    match kind {
        Kind::Glitch if moves => signal(t),
        Kind::Glitch => {
            let [_, _, n, step] = signal(t);
            [0.0, 0.0, n, step]
        }
        Kind::Air => [0.0; 4],
    }
}

/// How the glitch in `signal`, at the air's time `t`, moves the whole picture, as the shader's
/// `shift`: how far up the slip has lifted it, in the bar's units, how much wider the swell makes
/// it, as a share, and how far apart the slip has pulled its colours, from 0 to 1.
fn shift([glitch, through, n, _]: [f32; 4], t: f64) -> [f32; 3] {
    let smooth = |x: f32| x * x * (3.0 - 2.0 * x);
    if glitch == f32::from(Glitch::Slip as u8) {
        // It creeps up, slowly at first, faster, then slowing as it gets there, hesitating and
        // fluttering a little; hangs there while its colours pull apart; then the hold catches
        // it and it snaps back, the colours with it, overshooting a little before it settles.
        let creeping = (through / SLIP_HELD).min(1.0);
        let pulling = ((through - SLIP_HELD) / (SLIP_CATCH - SLIP_HELD)).clamp(0.0, 1.0);
        let caught = ((through - SLIP_CATCH) / (1.0 - SLIP_CATCH)).max(0.0);
        let hesitating = 1.0 - SLIP_HESITATE
            + SLIP_HESITATE * (TAU * (SLIP_HESITATIONS * creeping + SLIP_HESITATE_SHIFT * n)).sin();
        let flutter = SLIP_FLUTTER * creeping * (t * SLIP_FLUTTER_RATE).sin() as f32;
        let back = (-SLIP_SETTLE * caught).exp() * (SLIP_OVERSHOOT * caught).cos();
        let rise = (SLIP_REACH * super::TALL * smooth(creeping) * hesitating + flutter) * back;
        let split = smooth(pulling) * (1.0 - smooth((caught / SLIP_REJOIN).min(1.0)));
        [rise, 0.0, split]
    } else if glitch == f32::from(Glitch::Swell as u8) {
        let thump = smooth((through / SWELL_HIT).min(1.0)) * (1.0 - through) * (1.0 - through);
        [0.0, SWELL_GROW * thump, 0.0]
    } else {
        [0.0; 3]
    }
}

/// Whether the glitching tube is part-way through a glitch at the air's time `t`, so it is drawn
/// at the display's own rate rather than ten times a second.
fn signal_busy(t: f64) -> bool {
    signal(t)[0] > 0.0
}

/// What the tube is drawn with, besides its picture.
#[derive(Debug)]
pub struct Look {
    /// The bar's place, in logical pixels.
    pub area: Rectangle<i32, Logical>,
    /// Screen pixels to one of the bar's units.
    pub f: f32,
    pub kind: Kind,
    /// What the air flows round.
    pub bodies: Bodies,
    /// How strongly the air shows: less on a screen without the keyboard.
    pub strength: f32,
    pub ring: u32,
    pub alpha: f32,
    /// Whether the air moves: while the desktop is shown, without reduced motion, outside the
    /// power saver mode.
    pub moves: bool,
    pub now: f64,
}

impl Tube {
    /// The glitching tube degausses from the next frame, from `at` across the bar, in its units,
    /// as a change of workspace does.
    pub fn degauss_now(&mut self, at: f32) {
        self.degauss = Degauss::Asked(at);
    }

    /// How far the glitch the tube was last drawn with moved the point `x` along its picture and
    /// `y` down it, in the bar's units, for what is drawn over the picture to move with it: up as
    /// the slip lifts it, outwards as the swell widens it, and sideways as the wobble sways it
    /// there, and to and fro as a degauss shudders it, as the shader does, leaving out only the
    /// rows that jitter on their own.
    pub fn moved(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let Glitched {
            signal,
            t,
            shift: [rise, grow, _],
            wide,
            degauss,
        } = self.glitched;
        let mut dx = (x - wide / 2.0) * grow;
        if signal[0] == f32::from(Glitch::Wobble as u8) {
            let sync = (PI * signal[1]).sin().powi(2);
            let wave = SYNC_WAVE_MAIN * (y * SYNC_WAVE_MAIN_ROWS + t * SYNC_WAVE_MAIN_SPEED).sin()
                + (1.0 - SYNC_WAVE_MAIN)
                    * (y * SYNC_WAVE_SIDE_ROWS - t * SYNC_WAVE_SIDE_SPEED).sin();
            dx += sync * wave * SYNC_REACH;
        }
        if let Some(since) = degauss.filter(|&since| since < DEGAUSS_LONG as f32) {
            let k = since / DEGAUSS_LONG as f32;
            let smoothstep = |x: f32| x * x * (3.0 - 2.0 * x);
            let coil = smoothstep((since / DEGAUSS_ONSET).clamp(0.0, 1.0)) * (1.0 - k) * (1.0 - k);
            // The shader moves where the picture is read from, the other way to the picture.
            dx -= coil * (since * DEGAUSS_RATE).sin() * DEGAUSS_SHAKE;
        }
        (dx, -rise)
    }

    /// Whether a degauss waits for the next frame.
    #[cfg(test)]
    pub fn degauss_asked(&self) -> bool {
        matches!(self.degauss, Degauss::Asked(_))
    }

    /// Takes the bar's picture just painted at `now`, keeping the one before to fade out if
    /// `afterglow`.
    pub fn repainted(
        &mut self,
        renderer: &mut GlesRenderer,
        pixmap: &Pixmap,
        now: f64,
        afterglow: bool,
    ) {
        let (w, h) = (pixmap.width() as i32, pixmap.height() as i32);
        let before = self.picture.take();
        self.picture = renderer
            .import_memory(pixmap.data(), Fourcc::Abgr8888, (w, h).into(), false)
            .map_err(|err| tracing::warn!("couldn't upload the bar's picture: {err}"))
            .ok()
            .map(|texture| Picture {
                texture,
                size: (w, h).into(),
            });
        // Only a picture the same size can fade out under the new one.
        self.old = before.filter(|old| afterglow && Some(old.size) == self.size());
        self.changed = Some(now);
        if let Some(atlas) = self.atlas.as_mut() {
            atlas.filled = None;
        }
    }

    fn size(&self) -> Option<Size<i32, Physical>> {
        self.picture.as_ref().map(|picture| picture.size)
    }

    /// Lets the pictures go, in a style that doesn't need them, and the tube's programs with
    /// them; they are compiled again if the style comes back.
    pub fn forget(&mut self, renderer: &GlesRenderer) {
        self.picture = None;
        self.old = None;
        self.atlas = None;
        self.degauss = Degauss::None;
        shader::release::<Program, GlesTexProgram>(renderer);
        shader::release::<MapProgram, GlesTexProgram>(renderer);
        shader::release::<FlowProgram, GlesPixelProgram>(renderer);
    }

    /// The bar as `look` says. `None` without a picture, or if either shader didn't compile or
    /// the texture couldn't be made or drawn, so the bar is drawn as painted instead.
    pub fn element(&mut self, renderer: &mut GlesRenderer, look: &Look) -> Option<Shaded> {
        self.glitched = Glitched::default();
        let picture = self.picture.as_ref()?;
        let program = shader::program::<Program, _>(
            renderer,
            |renderer| {
                renderer.compile_custom_texture_shader(source(), &shader::names::<Uniforms>())
            },
            "the tube's",
        )?;
        let map = shader::program::<MapProgram, _>(
            renderer,
            |renderer| renderer.compile_custom_texture_shader(MAP, &shader::names::<MapUniforms>()),
            "the tube's glow map",
        )?;
        let flow = shader::program::<FlowProgram, _>(
            renderer,
            |renderer| {
                renderer
                    .compile_custom_pixel_shader(flow_source(), &shader::names::<FlowUniforms>())
            },
            "the tube's flow",
        )?;
        if let Degauss::Asked(at) = self.degauss {
            self.degauss = Degauss::Since(look.now, at);
        }
        let degauss = match self.degauss {
            Degauss::Since(from, at) if look.now - from < DEGAUSS_LONG => {
                Some([(look.now - from) as f32, at])
            }
            _ => None,
        };
        let smooth = look.kind == Kind::Glitch && (signal_busy(self.air.t) || degauss.is_some());
        let at = self.air.advance(look.now, look.moves, smooth);
        // Once the old picture has faded, it is let go and the shader no longer changes with it.
        let age = self.changed.map_or(f64::INFINITY, |at| look.now - at);
        if age > AFTERGLOW_LONG {
            self.old = None;
        }
        if self
            .atlas
            .as_ref()
            .is_none_or(|atlas| atlas.size != picture.size)
        {
            let whole = Atlas::whole(picture.size);
            let texture = renderer
                .create_buffer(Fourcc::Abgr8888, (whole.w, whole.h).into())
                .map_err(|err| tracing::warn!("no texture for the tube: {err}"))
                .ok()?;
            self.atlas = Some(Atlas {
                texture,
                size: picture.size,
                filled: None,
            });
        }
        let atlas = self.atlas.as_mut()?;
        if atlas.filled != Some(look.bodies) {
            let programs = Programs {
                map: &map,
                flow: &flow,
            };
            let old = self.old.as_ref();
            if let Err(err) = fill(renderer, atlas, picture, old, &programs, look) {
                tracing::warn!("couldn't draw the tube's glow: {err}");
                self.atlas = None;
                return None;
            }
            atlas.filled = Some(look.bodies);
            self.kept.changed();
        }
        let whole = Atlas::whole(atlas.size);
        let signal = shown_signal(look.kind, look.moves, at);
        let age = if self.old.is_some() {
            age as f32
        } else {
            NO_AFTERGLOW
        };
        let uniforms = Uniforms {
            frame: [
                atlas.size.w as f32,
                atlas.size.h as f32,
                look.f,
                whole.h as f32,
            ],
            air: [
                at as f32,
                look.strength,
                age,
                f32::from(u8::from(look.kind == Kind::Glitch)),
            ],
            signal,
            degauss: degauss
                .filter(|_| look.kind == Kind::Glitch)
                .unwrap_or([NO_DEGAUSS, 0.0]),
            shift: shift(signal, at),
            ring: rgb(look.ring),
        };
        self.glitched = Glitched {
            signal,
            t: at as f32,
            shift: uniforms.shift,
            wide: atlas.size.w as f32 / look.f,
            degauss: (uniforms.degauss[0] < NO_DEGAUSS).then_some(uniforms.degauss[0]),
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

/// The programs the atlas is filled with, besides plain copies.
struct Programs<'a> {
    map: &'a GlesTexProgram,
    flow: &'a GlesPixelProgram,
}

/// Draws into `atlas` the picture, the old one if there is one, the flow round `look`'s bodies and
/// the picture's map.
fn fill(
    renderer: &mut GlesRenderer,
    atlas: &mut Atlas,
    picture: &Picture,
    old: Option<&Picture>,
    programs: &Programs<'_>,
    look: &Look,
) -> Result<(), GlesError> {
    let f = look.f;
    let size = atlas.size;
    let cells = Atlas::cells(size);
    let whole = Atlas::whole(size);
    let mut target = renderer.bind(&mut atlas.texture)?;
    let mut frame = renderer.render(&mut target, whole, Transform::Normal)?;
    frame.clear(Color32F::TRANSPARENT, &[Rectangle::from_size(whole)])?;
    let source = Rectangle::from_size((size.w as f64, size.h as f64).into());
    for (texture, top) in
        std::iter::once((&picture.texture, 0)).chain(old.map(|old| (&old.texture, size.h)))
    {
        let rect = Rectangle::new((0, top).into(), size);
        frame.render_texture_from_to(
            texture,
            source,
            rect,
            &[Rectangle::from_size(size)],
            &[],
            Transform::Normal,
            1.0,
            None,
            &[],
        )?;
    }
    let (list, len) = shader::Uniforms::values(&FlowUniforms::new(size, f, &look.bodies)).listed();
    frame.render_pixel_shader_to(
        programs.flow,
        source,
        Rectangle::new((0, 2 * size.h).into(), size),
        (size.w, size.h).into(),
        Some(&[Rectangle::from_size(size)]),
        1.0,
        &list[..len],
    )?;
    let (list, len) = shader::Uniforms::values(&MapUniforms {
        frame: [size.w as f32, size.h as f32, f],
    })
    .listed();
    frame.render_texture_from_to(
        &picture.texture,
        source,
        Rectangle::new((0, 3 * size.h).into(), cells),
        &[Rectangle::from_size(cells)],
        &[],
        Transform::Normal,
        1.0,
        Some(programs.map),
        &list[..len],
    )?;
    // The bar is drawn from it later on the same context, which keeps the order of its
    // commands, so there is nothing to wait for.
    let _ordered = frame.finish()?;
    Ok(())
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

    fn moved(air: &mut Air, from: f64, secs: f64, fps: f64, moves: bool) -> Vec<f64> {
        let frames = (secs * fps) as usize;
        (0..=frames)
            .map(|n| air.advance(from + n as f64 / fps, moves, false))
            .collect()
    }

    #[test]
    fn the_air_is_drawn_ten_times_a_second_and_runs_at_the_clocks_pace() {
        let mut air = Air::starting_at(100.0);
        let seen = moved(&mut air, 10.0, 4.0, 60.0, true);
        let mut changes = seen.clone();
        changes.dedup();
        assert!(
            (39..=41).contains(&changes.len()),
            "{} changes",
            changes.len()
        );
        let went = seen.last().unwrap() - seen.first().unwrap();
        assert!((went - 4.0).abs() < 0.1, "went {went}");
    }

    #[test]
    fn standing_still_the_air_holds_and_takes_up_again_without_a_jump() {
        let mut air = Air::starting_at(100.0);
        let before = *moved(&mut air, 10.0, 1.0, 60.0, true).last().unwrap();
        let held = moved(&mut air, 11.0, 5.0, 60.0, false);
        assert!(held.iter().all(|&t| (t - before).abs() < 0.02), "it holds");
        let after = moved(&mut air, 16.0, 1.0, 60.0, true);
        assert!(
            after[0] - before < 0.3,
            "no jump: {} after {before}",
            after[0]
        );
    }

    #[test]
    fn every_period_of_the_air_divides_its_wrap_so_it_never_jumps() {
        for period in [(COMET_EVERY / SPEED) as f64, SWAY_A as f64, SWAY_B as f64] {
            let turns = WRAP / period;
            assert!((turns - turns.round()).abs() < 1e-9, "{period}");
        }
        let mut air = Air::starting_at(WRAP - 0.5);
        let seen = moved(&mut air, 0.0, 1.0, 60.0, true);
        assert!(seen.last().unwrap() < &1.0);
    }

    #[test]
    fn a_glitch_comes_now_and_then_never_on_a_beat_and_never_the_same_twice_running() {
        let (mut runs, mut was) = (Vec::<(f64, f64, f32)>::new(), 0.0_f32);
        let step = 0.005;
        let mut t = 0.0;
        while t < WRAP {
            let [glitch, through, _, _] = signal(t);
            assert!((0.0..1.0).contains(&through));
            assert_eq!(signal_busy(t), glitch > 0.0);
            if glitch > 0.0 && was != glitch {
                runs.push((t, t, glitch));
            }
            if glitch > 0.0 {
                runs.last_mut().unwrap().1 = t;
            }
            was = glitch;
            t += step;
        }
        assert_eq!(runs.len(), (WRAP / GLITCH_CYCLE) as usize, "one a cycle");
        let starts: Vec<f64> = runs.iter().map(|run| run.0).collect();
        let gaps: Vec<f64> = starts.windows(2).map(|pair| pair[1] - pair[0]).collect();
        let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
        assert!((6.5..=8.5).contains(&mean), "a glitch every {mean} s");
        assert!(
            gaps.iter().any(|gap| (gap - gaps[0]).abs() > 0.5),
            "not on a beat"
        );
        for pair in runs.windows(2) {
            assert!(pair[1].0 - pair[0].1 >= GLITCH_GAP_LEAST - 0.01, "{pair:?}");
            assert_ne!(pair[0].2, pair[1].2, "the same twice running: {pair:?}");
        }
        for run in &runs {
            let glitch = Glitch::ALL[run.2 as usize - 1];
            assert!(
                (run.1 - run.0 - glitch.long()).abs() < 0.02,
                "{glitch:?} {run:?}"
            );
        }
        // Every one is seen in each whole round of them.
        for round in runs.as_chunks::<{ Glitch::ALL.len() }>().0 {
            let mut seen: Vec<f32> = round.iter().map(|run| run.2).collect();
            seen.sort_by(f32::total_cmp);
            seen.dedup();
            assert_eq!(seen.len(), Glitch::ALL.len(), "{round:?}");
        }
        assert!(
            Glitch::ALL
                .iter()
                .enumerate()
                .all(|(n, &g)| g as usize == n + 1)
        );
        // The air's clock wraps on whole cycles, so none is cut short there.
        assert_eq!(WRAP % (GLITCH_CYCLE * Glitch::ALL.len() as f64), 0.0);
        assert!(
            Glitch::ALL
                .iter()
                .all(|g| g.long() + GLITCH_GAP_LEAST < GLITCH_CYCLE)
        );
    }

    #[test]
    fn holding_still_the_glitch_tube_never_freezes_part_way_through_a_glitch() {
        let mut t = 0.0;
        let mut checked = 0;
        while t < WRAP {
            if signal_busy(t) {
                let [glitch, through, _, _] = shown_signal(Kind::Glitch, false, t);
                assert!(glitch == 0.0 && through == 0.0, "quiet at {t}");
                assert_eq!(shown_signal(Kind::Glitch, true, t), signal(t));
                checked += 1;
            }
            t += 0.05;
        }
        assert!(checked > 0);
    }

    #[test]
    fn the_slip_creeps_up_half_the_bar_pulls_its_colours_apart_and_snaps_back() {
        let slip = f32::from(Glitch::Slip as u8);
        let long = Glitch::Slip.long();
        let at = |through: f32| shift([slip, through, 3.0, 0.0], 30.0 + f64::from(through) * long);
        let half = SLIP_REACH * super::super::TALL;
        let mut highest = 0.0_f32;
        let mut was = 0.0;
        let frames = (long * 60.0) as usize;
        for n in 0..frames {
            let through = n as f32 / frames as f32;
            let [rise, grow, split] = at(through);
            assert_eq!(grow, 0.0);
            highest = highest.max(rise);
            if through < SLIP_CATCH {
                // Creeping and hanging there, it never jumps from one frame to the next.
                assert!((rise - was).abs() < 1.0, "{rise} after {was} at {through}");
                if through < SLIP_HELD {
                    assert_eq!(split, 0.0, "no split while it creeps");
                }
            }
            was = rise;
        }
        assert!(
            highest > 0.8 * half && highest < 1.1 * half,
            "{highest} of {half}"
        );
        assert!(
            at(SLIP_CATCH)[2] > 0.95,
            "pulled apart as the hold catches it"
        );
        let [rise, _, split] = at(0.999);
        assert!(rise.abs() < 0.2 && split == 0.0, "settled: {rise} {split}");
        // Creeping is slow: half way up takes well over a second.
        let halfway = (0..frames)
            .find(|&n| at(n as f32 / frames as f32)[0] > half / 2.0)
            .unwrap();
        assert!(halfway as f64 / 60.0 > 1.0, "{halfway} frames");
    }

    #[test]
    fn what_is_drawn_over_the_picture_moves_with_it() {
        let mut tube = Tube::default();
        assert_eq!(tube.moved((100.0, 20.0)), (0.0, 0.0));
        tube.glitched = Glitched {
            signal: [f32::from(Glitch::Slip as u8), 0.5, 3.0, 0.0],
            t: 30.0,
            shift: [12.0, 0.0, 0.5],
            wide: 1500.0,
            degauss: None,
        };
        assert_eq!(tube.moved((100.0, 20.0)), (0.0, -12.0), "lifted");
        tube.glitched.shift = [0.0, 0.01, 0.0];
        let (left, _) = tube.moved((100.0, 20.0));
        let (right, _) = tube.moved((1400.0, 20.0));
        assert!(
            left < -6.0 && right > 6.0,
            "swollen outwards: {left} {right}"
        );
        tube.glitched.shift = [0.0; 3];
        tube.glitched.signal[0] = f32::from(Glitch::Wobble as u8);
        let (sway, rise) = tube.moved((100.0, 20.0));
        assert!(
            sway != 0.0 && sway.abs() <= SYNC_REACH && rise == 0.0,
            "{sway}"
        );
        // A degauss shudders it to and fro, and is over once its field has died.
        tube.glitched.signal[0] = 0.0;
        tube.glitched.degauss = Some(0.1);
        let (shake, _) = tube.moved((100.0, 20.0));
        assert!(shake != 0.0 && shake.abs() <= DEGAUSS_SHAKE, "{shake}");
        tube.glitched.degauss = Some(DEGAUSS_LONG as f32);
        assert_eq!(tube.moved((100.0, 20.0)), (0.0, 0.0));
    }

    #[test]
    fn while_the_signal_moves_smoothly_every_frame_is_drawn_and_otherwise_ten_a_second() {
        let mut air = Air::starting_at(100.0);
        let smooth: Vec<f64> = (0..=60)
            .map(|n| air.advance(10.0 + n as f64 / 60.0, true, true))
            .collect();
        let mut changes = smooth.clone();
        changes.dedup();
        assert_eq!(changes.len(), smooth.len());
    }

    #[test]
    fn the_old_picture_and_the_map_sit_under_the_picture() {
        let size = Size::<i32, Physical>::from((1920, 40));
        assert_eq!(Atlas::cells(size), (480, 20).into());
        assert_eq!(Atlas::whole(size), (1920, 140).into());
        let odd = Size::<i32, Physical>::from((1537, 41));
        assert_eq!(Atlas::cells(odd), (385, 21).into());
    }

    #[test]
    fn the_afterglow_has_gone_before_it_is_let_go() {
        for tau in AFTERGLOW {
            let left = (-(AFTERGLOW_LONG as f32) / tau).exp();
            assert!(left * 255.0 < 2.0, "{left}");
        }
        const {
            assert!(
                AFTERGLOW[1] > AFTERGLOW[0] && AFTERGLOW[1] > AFTERGLOW[2],
                "green lingers"
            )
        };
    }

    /// A bar `w` screen pixels wide and 40 tall with bright blocks across `blocks`.
    fn bar_with(w: u32, blocks: &[(u32, u32)]) -> Pixmap {
        let mut pixmap = Pixmap::new(w, 40).unwrap();
        pixmap.fill(resvg::tiny_skia::Color::from_rgba8(7, 8, 11, 235));
        for &(left, right) in blocks {
            let rect = resvg::tiny_skia::Rect::from_ltrb(left as f32, 12.0, right as f32, 28.0);
            let mut paint = resvg::tiny_skia::Paint::default();
            paint.set_color_rgba8(220, 225, 230, 255);
            pixmap.fill_rect(
                rect.unwrap(),
                &paint,
                resvg::tiny_skia::Transform::identity(),
                None,
            );
        }
        pixmap
    }

    #[test]
    fn the_air_flows_round_each_group_of_things_on_the_bar_never_through_text() {
        // The apps button and five numbers close together, a title, the clock and the icons.
        let blocks = [
            (14, 36),
            (61, 69),
            (97, 105),
            (133, 141),
            (500, 700),
            (880, 1050),
            (1700, 1720),
            (1740, 1760),
        ];
        let found = bodies(&bar_with(1920, &blocks), 1.0);
        assert_eq!(
            &found[..4],
            &[
                (14.0, 141.0),
                (500.0, 700.0),
                (880.0, 1050.0),
                (1700.0, 1760.0)
            ]
        );
        assert!(found[4..].iter().all(|&body| body == NOWHERE));
        // In the bar's units at another scale.
        let doubled = bodies(&bar_with(400, &[(20, 60)]), 2.0);
        assert_eq!(doubled[0], (10.0, 30.0));
    }

    #[test]
    fn more_groups_than_the_shader_takes_join_the_nearest_first() {
        let blocks: Vec<(u32, u32)> = (0..12).map(|n| (n * 150 + 10, n * 150 + 20)).collect();
        let mut blocks = blocks;
        // These two are nearer each other than any others.
        blocks[5] = (760, 770);
        blocks[6] = (810, 820);
        let found = bodies(&bar_with(1920, &blocks), 1.0);
        assert!(found.iter().all(|&body| body != NOWHERE));
        assert!(found.contains(&(760.0, 820.0)), "{found:?}");
        assert!(
            found.windows(2).all(|pair| pair[0].1 < pair[1].0),
            "in order: {found:?}"
        );
    }

    #[test]
    fn the_shared_numbers_are_declared_after_the_precision() {
        let source = source();
        let precision = source.find("precision highp float;").unwrap();
        for name in [
            "SPEED",
            "SPACING",
            "STREAM_REACH",
            "AFTERGLOW_G",
            "MAP_X",
            "SPREAD_LEAST",
        ] {
            let declared = source.find(&format!("const float {name} = "));
            assert!(declared.is_some_and(|at| at > precision), "{name}");
        }
        let flow = flow_source();
        let precision = flow.find("precision highp float;").unwrap();
        for name in ["BODY_HALF", "BODY_Y", "STREAM_REACH", "GRADIENT_MOST"] {
            let declared = flow.find(&format!("const float {name} = "));
            assert!(declared.is_some_and(|at| at > precision), "{name}");
        }
    }
}
