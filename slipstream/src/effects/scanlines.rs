//! Faint scanlines laid over a box, as a tube's are: every other screen row darkened, drawn by one
//! small pixel shader. A drawer lays them over its card while its pieces power up or down.
//!
//! The box is placed from sub-pixel positions, and nothing is baked on the CPU's side.

use smithay::{
    backend::renderer::gles::{GlesPixelProgram, GlesRenderer},
    utils::{Logical, Physical, Rectangle},
};

use super::shader::{self, Kept, Shared, Uniforms, Values};

const SOURCE: &str = r#"precision highp float;

varying vec2 v_coords;
uniform float alpha;
#if defined(DEBUG_FLAGS)
uniform float tint;
#endif

// The area's top-left corner and size, in screen pixels.
uniform vec4 frame;
// The box's left, right, top and foot, in screen pixels.
uniform vec4 bounds;
// How dark the scanlines are.
uniform float dark;

void main() {
    vec2 at = v_coords * frame.zw + frame.xy;
    float across = clamp(min(at.x + 0.5, bounds.y) - max(at.x - 0.5, bounds.x), 0.0, 1.0);
    float down = clamp(min(at.y + 0.5, bounds.w) - max(at.y - 0.5, bounds.z), 0.0, 1.0);
    float line = mod(floor(at.y), 2.0) < 1.0 ? dark : 0.0;
    vec4 color = vec4(0.0, 0.0, 0.0, line * across * down * alpha);
#if defined(DEBUG_FLAGS)
    if (tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif
    gl_FragColor = color;
}
"#;

/// Faint scanlines over a box, in logical pixels: every other screen row darkened by `dark`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scanlines {
    pub rect: Rectangle<f64, Logical>,
    pub dark: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct ScanUniforms {
    frame: [f32; 4],
    bounds: [f32; 4],
    dark: [f32; 1],
}

impl Uniforms for ScanUniforms {
    fn values(&self) -> Values {
        Values::default()
            .with("frame", self.frame)
            .with("bounds", self.bounds)
            .with("dark", self.dark)
    }
}

impl Scanlines {
    /// Where they are drawn and the shader's numbers, on a screen at `scale`; `None` when they
    /// don't show.
    fn uniforms(&self, scale: f64) -> Option<(Rectangle<i32, Logical>, ScanUniforms)> {
        let r = self.rect;
        if self.dark <= 0.0 || r.size.h < 1.0 || r.size.w < 1.0 {
            return None;
        }
        let (left, top) = (r.loc.x.floor(), r.loc.y.floor());
        let (right, bottom) = ((r.loc.x + r.size.w).ceil(), (r.loc.y + r.size.h).ceil());
        let area = Rectangle::<i32, Logical>::new(
            (left as i32, top as i32).into(),
            ((right - left) as i32, (bottom - top) as i32).into(),
        );
        let screen: Rectangle<i32, Physical> = area.to_physical_precise_round(scale);
        Some((
            area,
            ScanUniforms {
                frame: [
                    screen.loc.x as f32,
                    screen.loc.y as f32,
                    screen.size.w as f32,
                    screen.size.h as f32,
                ],
                bounds: [
                    (r.loc.x * scale) as f32,
                    ((r.loc.x + r.size.w) * scale) as f32,
                    (r.loc.y * scale) as f32,
                    ((r.loc.y + r.size.h) * scale) as f32,
                ],
                dark: [self.dark.min(1.0)],
            },
        ))
    }
}

/// The program's name in the GL context's keeping.
struct Program;

fn program(renderer: &mut GlesRenderer) -> Option<GlesPixelProgram> {
    shader::program::<Program, _>(
        renderer,
        |renderer| renderer.compile_custom_pixel_shader(SOURCE, &shader::names::<ScanUniforms>()),
        "the scanlines'",
    )
}

/// One set of scanlines, kept from frame to frame.
#[derive(Debug, Default)]
pub struct ScanlineLayer(Kept);

impl ScanlineLayer {
    /// `scanlines` on a screen at `scale`; `None` when they don't show.
    pub fn scanlines(
        &mut self,
        renderer: &mut GlesRenderer,
        scanlines: &Scanlines,
        scale: f64,
    ) -> Option<Shared> {
        let (area, uniforms) = scanlines.uniforms(scale)?;
        Some(self.0.pixel(program(renderer)?, area, &uniforms))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn over(dark: f32) -> Scanlines {
        Scanlines {
            rect: Rectangle::new((100.3, 50.0).into(), (300.0, 200.4).into()),
            dark,
        }
    }

    #[test]
    fn scanlines_cover_the_whole_pixels_round_their_boundsand_place_it_exactly() {
        let (area, uniforms) = over(0.38).uniforms(1.25).unwrap();
        assert_eq!(area, Rectangle::new((100, 50).into(), (301, 201).into()));
        assert!((uniforms.bounds[0] - 125.375).abs() < 1e-4);
        assert!((uniforms.bounds[3] - 313.0).abs() < 1e-4);
    }

    #[test]
    fn scanlines_with_no_darkness_or_no_boundsare_not_drawn() {
        assert!(over(0.0).uniforms(1.0).is_none());
        let flat = Scanlines {
            rect: Rectangle::new((0.0, 0.0).into(), (300.0, 0.5).into()),
            dark: 0.5,
        };
        assert!(flat.uniforms(1.0).is_none());
    }
}
