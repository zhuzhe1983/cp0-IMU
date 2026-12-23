//! Hyper-realistic procedural skeuomorphic renderer for `IMU` (`cp0-imu`).
//!
//! Renders 5 authentic physical material families with strict visual consistency
//! across all 3 XYZ gravity-matched orientations (Z Flat 2D Bullseye 320x170,
//! X Horizontal Bar 320x170, Y Vertical Plumb 170x320):
//!   0. WOOD     — Hand-oiled American walnut hardwood, brushed solid brass end-caps, amber-honey fluid
//!   1. PLASTIC  — Jobsite safety-yellow ABS + black ribbed rubber bumpers, reflective grey LCD, neon green fluid
//!   2. BRASS    — Pure satin-brushed solid antique brass, knurled bezels, pale celadon-emerald fluid
//!   3. ALUMINUM — CNC-milled raw 6061 silver billet, engraved mm ruler ticks, machinist cobalt-blue fluid
//!   4. CARBON   — Matte 2x2 twill woven carbon fiber, dark titanium frame, vermilion ticks, sapphire cyan fluid
//!
//! Static chassis faceplates are rendered once at 2x supersampling (SSAA) and cached;
//! dynamic optical glass vials, refractive air bubbles, caustic reflections, 7-segment LCD/OLED,
//! emerald jewel LED, and tactile softkey bar composite at 60 FPS with analytical anti-aliasing.

use std::collections::HashMap;
use std::f32::consts::PI;

use crate::imu::{ActiveLayout, LevelState, OrientationSetting, canvas_dims};

pub const STYLE_COUNT: usize = 5;

pub fn style_name(style: usize) -> &'static str {
    match style % STYLE_COUNT {
        0 => "WOOD",
        1 => "PLASTIC",
        2 => "BRASS",
        3 => "ALUMINUM",
        _ => "CARBON",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum LayoutKind {
    Flat,
    Horiz,
    Vert,
}

impl From<ActiveLayout> for LayoutKind {
    fn from(value: ActiveLayout) -> Self {
        if value.is_flat() {
            Self::Flat
        } else if value.is_portrait() {
            Self::Vert
        } else {
            Self::Horiz
        }
    }
}

/// Simple RGB888 software framebuffer canvas.
#[derive(Clone)]
pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub buf: Vec<u8>,
}

impl Canvas {
    pub fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            buf: vec![0u8; w * h * 3],
        }
    }

    #[inline]
    pub fn set_rgb(&mut self, x: i32, y: i32, c: [u8; 3]) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = (y as usize * self.w + x as usize) * 3;
        self.buf[i] = c[0];
        self.buf[i + 1] = c[1];
        self.buf[i + 2] = c[2];
    }

    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, c: [f32; 3], a: f32) {
        if a <= 0.001 || x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let a = a.min(1.0);
        let inv = 1.0 - a;
        let i = (y as usize * self.w + x as usize) * 3;
        self.buf[i] = (self.buf[i] as f32 * inv + c[0] * a).clamp(0.0, 255.0) as u8;
        self.buf[i + 1] = (self.buf[i + 1] as f32 * inv + c[1] * a).clamp(0.0, 255.0) as u8;
        self.buf[i + 2] = (self.buf[i + 2] as f32 * inv + c[2] * a).clamp(0.0, 255.0) as u8;
    }

    #[inline]
    pub fn add_glow(&mut self, x: i32, y: i32, c: [f32; 3], intensity: f32) {
        if intensity <= 0.001 || x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let i = (y as usize * self.w + x as usize) * 3;
        self.buf[i] = (self.buf[i] as f32 + c[0] * intensity).clamp(0.0, 255.0) as u8;
        self.buf[i + 1] = (self.buf[i + 1] as f32 + c[1] * intensity).clamp(0.0, 255.0) as u8;
        self.buf[i + 2] = (self.buf[i + 2] as f32 + c[2] * intensity).clamp(0.0, 255.0) as u8;
    }

    pub fn blit_at(&mut self, src: &Canvas, dx: i32, dy: i32) {
        for sy in 0..src.h {
            let ty = dy + sy as i32;
            if ty < 0 || ty >= self.h as i32 {
                continue;
            }
            for sx in 0..src.w {
                let tx = dx + sx as i32;
                if tx < 0 || tx >= self.w as i32 {
                    continue;
                }
                let si = (sy * src.w + sx) * 3;
                let di = (ty as usize * self.w + tx as usize) * 3;
                self.buf[di] = src.buf[si];
                self.buf[di + 1] = src.buf[si + 1];
                self.buf[di + 2] = src.buf[si + 2];
            }
        }
    }

    pub fn downsample_2x(&self) -> Self {
        let nw = self.w / 2;
        let nh = self.h / 2;
        let mut out = Self::new(nw, nh);
        for y in 0..nh {
            for x in 0..nw {
                let mut sum = [0u32; 3];
                for dy in 0..2 {
                    for dx in 0..2 {
                        let si = ((y * 2 + dy) * self.w + (x * 2 + dx)) * 3;
                        sum[0] += self.buf[si] as u32;
                        sum[1] += self.buf[si + 1] as u32;
                        sum[2] += self.buf[si + 2] as u32;
                    }
                }
                let di = (y * nw + x) * 3;
                out.buf[di] = ((sum[0] + 2) >> 2) as u8;
                out.buf[di + 1] = ((sum[1] + 2) >> 2) as u8;
                out.buf[di + 2] = ((sum[2] + 2) >> 2) as u8;
            }
        }
        out
    }
}

#[derive(Clone, Copy)]
struct VialPalette {
    fluid_dark: [f32; 3],
    fluid_mid: [f32; 3],
    fluid_bright: [f32; 3],
    caustic: [f32; 3],
    ring_col: [f32; 3],
    bubble_core: [f32; 3],
    bubble_rim: [f32; 3],
    ferrule_light: [f32; 3],
    ferrule_dark: [f32; 3],
    knurled_ferrules: bool,
}

fn palette_for_style(style: usize) -> VialPalette {
    match style % STYLE_COUNT {
        // 0: WOOD — Warm amber-honey alcohol fluid + solid brass ferrules
        0 => VialPalette {
            fluid_dark: [132.0, 68.0, 10.0],
            fluid_mid: [232.0, 154.0, 22.0],
            fluid_bright: [255.0, 228.0, 112.0],
            caustic: [255.0, 174.0, 36.0],
            ring_col: [26.0, 16.0, 8.0],
            bubble_core: [254.0, 238.0, 192.0],
            bubble_rim: [78.0, 38.0, 6.0],
            ferrule_light: [224.0, 194.0, 124.0],
            ferrule_dark: [92.0, 70.0, 32.0],
            knurled_ferrules: false,
        },
        // 1: PLASTIC — High-visibility Stabila neon yellow-green fluid + dark matte ABS collars
        1 => VialPalette {
            fluid_dark: [56.0, 112.0, 12.0],
            fluid_mid: [148.0, 214.0, 28.0],
            fluid_bright: [228.0, 255.0, 112.0],
            caustic: [132.0, 232.0, 36.0],
            ring_col: [18.0, 22.0, 16.0],
            bubble_core: [224.0, 250.0, 194.0],
            bubble_rim: [26.0, 56.0, 10.0],
            ferrule_light: [78.0, 82.0, 88.0],
            ferrule_dark: [24.0, 26.0, 30.0],
            knurled_ferrules: false,
        },
        // 2: BRASS — Heritage surveyor pale celadon-emerald fluid + knurled solid brass collars
        2 => VialPalette {
            fluid_dark: [108.0, 142.0, 98.0],
            fluid_mid: [184.0, 214.0, 168.0],
            fluid_bright: [238.0, 250.0, 226.0],
            caustic: [96.0, 214.0, 96.0],
            ring_col: [24.0, 32.0, 22.0],
            bubble_core: [238.0, 248.0, 234.0],
            bubble_rim: [40.0, 62.0, 36.0],
            ferrule_light: [222.0, 192.0, 126.0],
            ferrule_dark: [84.0, 64.0, 30.0],
            knurled_ferrules: true,
        },
        // 3: ALUMINUM — CNC machinist cobalt-ice blue fluid + polished stainless collars
        3 => VialPalette {
            fluid_dark: [18.0, 74.0, 148.0],
            fluid_mid: [48.0, 152.0, 242.0],
            fluid_bright: [176.0, 234.0, 255.0],
            caustic: [68.0, 184.0, 255.0],
            ring_col: [16.0, 24.0, 36.0],
            bubble_core: [218.0, 244.0, 255.0],
            bubble_rim: [12.0, 44.0, 94.0],
            ferrule_light: [216.0, 222.0, 228.0],
            ferrule_dark: [82.0, 88.0, 96.0],
            knurled_ferrules: false,
        },
        // 4: CARBON FIBER — Sapphire cyan-teal fluid + vermilion etched ticks + black titanium collars
        _ => VialPalette {
            fluid_dark: [12.0, 86.0, 90.0],
            fluid_mid: [38.0, 186.0, 178.0],
            fluid_bright: [152.0, 252.0, 244.0],
            caustic: [46.0, 236.0, 222.0],
            ring_col: [228.0, 76.0, 34.0],
            bubble_core: [208.0, 252.0, 248.0],
            bubble_rim: [10.0, 52.0, 58.0],
            ferrule_light: [122.0, 126.0, 134.0],
            ferrule_dark: [24.0, 26.0, 30.0],
            knurled_ferrules: false,
        },
    }
}

pub struct Renderer {
    cache: HashMap<(usize, LayoutKind), Canvas>,
    frame: Canvas,
}

impl Renderer {
    pub fn new() -> Self {
        Self {
            cache: HashMap::new(),
            frame: Canvas::new(320, 170),
        }
    }

    pub fn render(
        &mut self,
        style: usize,
        state: &LevelState,
        sound_on: bool,
        toast: Option<&str>,
    ) -> &Canvas {
        let style = style % STYLE_COUNT;
        let kind = LayoutKind::from(state.layout);
        let (w, h) = canvas_dims(state.layout);

        let bg = self
            .cache
            .entry((style, kind))
            .or_insert_with(|| build_static_faceplate(style, kind, w, h));

        if self.frame.w != w || self.frame.h != h {
            self.frame = Canvas::new(w, h);
        }
        self.frame.buf.copy_from_slice(&bg.buf);

        let pal = palette_for_style(style);
        match (style, kind) {
            (0, LayoutKind::Flat) => draw_dynamic_wood_flat(&mut self.frame, state, &pal),
            (0, LayoutKind::Horiz) => draw_dynamic_wood_horiz(&mut self.frame, state, &pal),
            (0, LayoutKind::Vert) => draw_dynamic_wood_vert(&mut self.frame, state, &pal),

            (1, LayoutKind::Flat) => draw_dynamic_plastic_flat(&mut self.frame, state, &pal),
            (1, LayoutKind::Horiz) => draw_dynamic_plastic_horiz(&mut self.frame, state, &pal),
            (1, LayoutKind::Vert) => draw_dynamic_plastic_vert(&mut self.frame, state, &pal),

            (2, LayoutKind::Flat) => draw_dynamic_brass_flat(&mut self.frame, state, &pal),
            (2, LayoutKind::Horiz) => draw_dynamic_brass_horiz(&mut self.frame, state, &pal),
            (2, LayoutKind::Vert) => draw_dynamic_brass_vert(&mut self.frame, state, &pal),

            (3, LayoutKind::Flat) => draw_dynamic_aluminum_flat(&mut self.frame, state, &pal),
            (3, LayoutKind::Horiz) => draw_dynamic_aluminum_horiz(&mut self.frame, state, &pal),
            (3, LayoutKind::Vert) => draw_dynamic_aluminum_vert(&mut self.frame, state, &pal),

            (_, LayoutKind::Flat) => draw_dynamic_carbon_flat(&mut self.frame, state, &pal),
            (_, LayoutKind::Horiz) => draw_dynamic_carbon_horiz(&mut self.frame, state, &pal),
            (_, LayoutKind::Vert) => draw_dynamic_carbon_vert(&mut self.frame, state, &pal),
        }

        draw_softkey_bar(&mut self.frame, style, state, sound_on);

        if let Some(msg) = toast {
            draw_toast(&mut self.frame, style, msg);
        }

        &self.frame
    }
}

// ============================================================================
//  2x SUPERSAMPLED STATIC FACEPLATES (5 STYLES x 3 XYZ ORIENTATIONS)
// ============================================================================

fn build_static_faceplate(style: usize, kind: LayoutKind, w: usize, h: usize) -> Canvas {
    let mut hi = Canvas::new(w * 2, h * 2);
    match style % STYLE_COUNT {
        0 => bake_wood(&mut hi, kind),
        1 => bake_plastic(&mut hi, kind),
        2 => bake_brass(&mut hi, kind),
        3 => bake_aluminum(&mut hi, kind),
        _ => bake_carbon(&mut hi, kind),
    }
    hi.downsample_2x()
}

// --- STYLE 0: HANDCRAFTED WALNUT WOOD & SOLID BRASS END-CAPS ---
fn bake_wood(c: &mut Canvas, kind: LayoutKind) {
    let (w, h) = (c.w as f32, c.h as f32);
    let s = 2.0;

    // 1. Oiled dark American walnut hardwood full body (horizontal grain in landscape, vertical in portrait)
    let horiz_grain = kind != LayoutKind::Vert;
    draw_walnut_body(c, 0.0, 0.0, w, h, horiz_grain);

    // Subtle wood top bevel gleam & dark milled shadow edge
    draw_chamfer_frame(c, 0.0, 0.0, w, h, 7.0 * s, [156.0, 108.0, 66.0], [28.0, 16.0, 8.0], 2.2 * s, true);

    match kind {
        LayoutKind::Flat | LayoutKind::Horiz => {
            // Left & right brushed solid brass protective end-caps (0..22 and 298..320)
            draw_brushed_metal_rect(c, 0.0, 0.0, 21.0 * s, 152.0 * s, 3.0 * s, false, [206.0, 176.0, 108.0]);
            draw_brushed_metal_rect(c, w - 21.0 * s, 0.0, 21.0 * s, 152.0 * s, 3.0 * s, false, [206.0, 176.0, 108.0]);
            draw_chamfer_frame(c, 0.0, 0.0, 21.0 * s, 152.0 * s, 3.0 * s, [246.0, 224.0, 162.0], [92.0, 70.0, 30.0], 1.4 * s, false);
            draw_chamfer_frame(c, w - 21.0 * s, 0.0, 21.0 * s, 152.0 * s, 3.0 * s, [246.0, 224.0, 162.0], [92.0, 70.0, 30.0], 1.4 * s, false);
            draw_groove_v(c, 21.0 * s, 0.0, 152.0 * s, s);
            draw_groove_v(c, w - 21.0 * s, 0.0, 152.0 * s, s);

            // 4 slotted solid brass screws on the brass end-caps
            draw_slotted_screw(c, 10.5 * s, 14.0 * s, 4.8 * s, 0.7);
            draw_slotted_screw(c, w - 10.5 * s, 14.0 * s, 4.8 * s, -0.65);
            draw_slotted_screw(c, 10.5 * s, 138.0 * s, 4.8 * s, -0.5);
            draw_slotted_screw(c, w - 10.5 * s, 138.0 * s, 4.8 * s, 0.8);

            if kind == LayoutKind::Flat {
                // Z Flat: Large knurled solid brass 2D bullseye left + riveted brass plaque + dark bronze LCD right
                draw_knurled_ring(c, 84.0 * s, 76.0 * s, 50.0 * s, 40.5 * s, 88, [202.0, 172.0, 104.0]);
                draw_brass_plaque(c, 156.0 * s, 18.0 * s, 126.0 * s, 19.0 * s, s);
                draw_lcd_housing(c, 148.0 * s, 46.0 * s, 138.0 * s, 60.0 * s, 6.0 * s, [76.0, 56.0, 32.0], s);
                draw_brass_plaque(c, 228.0 * s, 118.0 * s, 58.0 * s, 17.0 * s, s);
            } else {
                // X Horiz: Brass-framed horizontal amber vial, auxiliary brass bullseye, bronze LCD right
                draw_brass_plaque(c, 106.0 * s, 11.0 * s, 108.0 * s, 17.0 * s, s);
                draw_brushed_metal_rect(c, 30.0 * s, 46.0 * s, 146.0 * s, 58.0 * s, 7.0 * s, true, [204.0, 174.0, 106.0]);
                draw_chamfer_frame(c, 30.0 * s, 46.0 * s, 146.0 * s, 58.0 * s, 7.0 * s, [246.0, 224.0, 164.0], [88.0, 66.0, 28.0], 1.5 * s, false);
                draw_milled_cavity(c, 36.0 * s, 52.0 * s, 134.0 * s, 46.0 * s, 5.0 * s, [84.0, 62.0, 30.0], s);
                draw_knurled_ring(c, 197.0 * s, 75.0 * s, 16.5 * s, 12.8 * s, 36, [202.0, 172.0, 104.0]);
                draw_lcd_housing(c, 218.0 * s, 44.0 * s, 74.0 * s, 62.0 * s, 6.0 * s, [76.0, 56.0, 32.0], s);
            }
        }
        LayoutKind::Vert => {
            // Top & bottom brushed solid brass protective end-caps (y=0..18 and y=273..291)
            draw_brushed_metal_rect(c, 0.0, 0.0, w, 18.0 * s, 3.0 * s, true, [206.0, 176.0, 108.0]);
            draw_brushed_metal_rect(c, 0.0, 273.0 * s, w, 18.0 * s, 3.0 * s, true, [206.0, 176.0, 108.0]);
            draw_chamfer_frame(c, 0.0, 0.0, w, 18.0 * s, 3.0 * s, [246.0, 224.0, 162.0], [92.0, 70.0, 30.0], 1.4 * s, false);
            draw_chamfer_frame(c, 0.0, 273.0 * s, w, 18.0 * s, 3.0 * s, [246.0, 224.0, 162.0], [92.0, 70.0, 30.0], 1.4 * s, false);
            draw_groove_h(c, 0.0, w, 18.0 * s, s);
            draw_groove_h(c, 0.0, w, 273.0 * s, s);

            for &(sx, sy) in &[
                (12.0 * s, 9.0 * s),
                (w - 12.0 * s, 9.0 * s),
                (12.0 * s, 282.0 * s),
                (w - 12.0 * s, 282.0 * s),
            ] {
                draw_slotted_screw(c, sx, sy, 4.4 * s, 0.65);
            }

            // Riveted brass IMU · PLUMB plaque (28..142, 28..48)
            draw_brass_plaque(c, 28.0 * s, 28.0 * s, 114.0 * s, 20.0 * s, s);
            // Brass-framed transverse amber plumb vial (16..154, 60..114)
            draw_brushed_metal_rect(c, 16.0 * s, 60.0 * s, 138.0 * s, 54.0 * s, 7.0 * s, true, [204.0, 174.0, 106.0]);
            draw_chamfer_frame(c, 16.0 * s, 60.0 * s, 138.0 * s, 54.0 * s, 7.0 * s, [246.0, 224.0, 164.0], [88.0, 66.0, 28.0], 1.5 * s, false);
            draw_milled_cavity(c, 22.0 * s, 66.0 * s, 126.0 * s, 42.0 * s, 5.0 * s, [84.0, 62.0, 30.0], s);
            // Dark bronze digital display (18..152, 126..182)
            draw_lcd_housing(c, 18.0 * s, 126.0 * s, 134.0 * s, 56.0 * s, 6.0 * s, [76.0, 56.0, 32.0], s);
            // Lower knurled brass circular bullseye (85, 228, r=31)
            draw_knurled_ring(c, 85.0 * s, 228.0 * s, 31.0 * s, 24.0 * s, 64, [202.0, 172.0, 104.0]);
        }
    }
}

// --- STYLE 1: JOBSITE TOOL PLASTIC (Safety-Yellow ABS + Charcoal TPR Rubber + Reflective Grey LCD) ---
fn bake_plastic(c: &mut Canvas, kind: LayoutKind) {
    let (w, h) = (c.w as f32, c.h as f32);
    let s = 2.0;

    // 1. High-visibility safety-yellow micro-textured injection-molded ABS polymer body
    for py in 0..c.h {
        let ny = py as f32 / h;
        let sheen = 1.0 - (ny - 0.34).powi(2) * 0.44;
        for px in 0..c.w {
            let nx = px as f32 / w;
            let edge = 1.0 - (nx - 0.5).powi(2) * 0.16;
            let peb = (hash2(px as i32, py as i32) - 0.5) * 10.0;
            let r = (242.0 * sheen * edge + peb).clamp(0.0, 255.0) as u8;
            let g = (188.0 * sheen * edge + peb * 0.8).clamp(0.0, 255.0) as u8;
            let b = (14.0 * sheen * edge + peb * 0.2).clamp(0.0, 255.0) as u8;
            c.set_rgb(px as i32, py as i32, [r, g, b]);
        }
    }
    draw_chamfer_frame(c, 0.0, 0.0, w, h, 8.0 * s, [255.0, 236.0, 128.0], [116.0, 82.0, 4.0], 2.5 * s, true);

    match kind {
        LayoutKind::Flat | LayoutKind::Horiz => {
            // Left & right matte charcoal TPR ribbed rubber shock bumpers
            draw_rubber_bumper_side(c, 0.0, 22.0 * s, 18.0 * s, 108.0 * s, true, s);
            draw_rubber_bumper_side(c, w - 18.0 * s, 22.0 * s, 18.0 * s, 108.0 * s, false, s);

            // 4 recessed black Torx/hex socket screws
            for &(sx, sy) in &[
                (12.0 * s, 11.0 * s),
                (w - 12.0 * s, 11.0 * s),
                (12.0 * s, 141.0 * s),
                (w - 12.0 * s, 141.0 * s),
            ] {
                draw_hex_screw(c, sx, sy, 5.2 * s);
            }

            // Deeply molded charcoal-grey textured ABS central instrument bay (22..298, 22..136)
            draw_recessed_bezel(c, 22.0 * s, 20.0 * s, w - 44.0 * s, 116.0 * s, 11.0 * s, [44.0, 47.0, 52.0], [255.0, 224.0, 92.0], s);
            draw_abs_deck(c, 26.0 * s, 24.0 * s, w - 52.0 * s, 108.0 * s, 9.0 * s);

            if kind == LayoutKind::Flat {
                // Big neon green 2D bullseye bezel left (cx=84, cy=78, r=46)
                draw_circle_bezel(c, 84.0 * s, 78.0 * s, 47.5 * s, 40.5 * s, [76.0, 80.0, 86.0], [16.0, 18.0, 20.0]);
                // Molded recessed reflective monochrome grey-green hardware LCD right (144..284, 38..106)
                draw_mono_lcd_housing(c, 144.0 * s, 38.0 * s, 140.0 * s, 66.0 * s, 6.0 * s, s);
            } else {
                // Molded IMU recessed emblem top-left + mini bullseye left (cx=59, cy=86)
                draw_recessed_bezel(c, 37.0 * s, 34.0 * s, 44.0 * s, 20.0 * s, 4.0 * s, [34.0, 37.0, 41.0], [72.0, 76.0, 82.0], s);
                draw_circle_bezel(c, 59.0 * s, 88.0 * s, 21.0 * s, 16.5 * s, [76.0, 80.0, 86.0], [16.0, 18.0, 20.0]);
                // Center deeply molded ABS vial cavity (90..206, 40..112)
                draw_milled_cavity(c, 90.0 * s, 40.0 * s, 116.0 * s, 72.0 * s, 9.0 * s, [38.0, 41.0, 46.0], s);
                // Reflective monochrome grey-green LCD right (214..288, 42..98)
                draw_mono_lcd_housing(c, 214.0 * s, 42.0 * s, 74.0 * s, 56.0 * s, 5.0 * s, s);
            }
        }
        LayoutKind::Vert => {
            // Top & bottom black ribbed rubber shock caps + 4 corner hex screws
            draw_rubber_bumper_cap(c, 22.0 * s, 0.0, w - 44.0 * s, 17.0 * s, true, s);
            draw_rubber_bumper_cap(c, 22.0 * s, 274.0 * s, w - 44.0 * s, 17.0 * s, false, s);
            for &(sx, sy) in &[
                (11.0 * s, 11.0 * s),
                (w - 11.0 * s, 11.0 * s),
                (11.0 * s, 280.0 * s),
                (w - 11.0 * s, 280.0 * s),
            ] {
                draw_hex_screw(c, sx, sy, 4.8 * s);
            }

            // Deeply molded charcoal ABS vertical instrument bay (14..156, 22..269)
            draw_recessed_bezel(c, 14.0 * s, 22.0 * s, w - 28.0 * s, 247.0 * s, 10.0 * s, [44.0, 47.0, 52.0], [255.0, 224.0, 92.0], s);
            draw_abs_deck(c, 18.0 * s, 26.0 * s, w - 36.0 * s, 239.0 * s, 8.0 * s);

            // Molded IMU · PLUMB top badge recess
            draw_recessed_bezel(c, 28.0 * s, 33.0 * s, 114.0 * s, 20.0 * s, 4.0 * s, [34.0, 37.0, 41.0], [72.0, 76.0, 82.0], s);
            // Molded cavity for transverse plumb vial (22..148, 62..120)
            draw_milled_cavity(c, 22.0 * s, 62.0 * s, 126.0 * s, 58.0 * s, 8.0 * s, [38.0, 41.0, 46.0], s);
            // Reflective monochrome grey-green LCD (24..146, 130..188)
            draw_mono_lcd_housing(c, 24.0 * s, 130.0 * s, 122.0 * s, 58.0 * s, 5.0 * s, s);
            // Lower neon circular plumb bullseye bezel (85, 231, r=26)
            draw_circle_bezel(c, 85.0 * s, 231.0 * s, 26.5 * s, 21.5 * s, [76.0, 80.0, 86.0], [16.0, 18.0, 20.0]);
        }
    }
}

// --- STYLE 2: PURE SOLID SATIN-BRUSHED BRASS (Horology / Surveyor Brass) ---
fn bake_brass(c: &mut Canvas, kind: LayoutKind) {
    let (w, h) = (c.w as f32, c.h as f32);
    let s = 2.0;

    // 1. Pure solid satin-brushed brass body across full chassis (no wood side strips!)
    for py in 0..c.h {
        let ny = py as f32 / h;
        let streak_row = (hash2(0, py as i32) - 0.5) * 8.0;
        let vert_light = 1.09 - ny * 0.26;
        for px in 0..c.w {
            let nx = px as f32 / w;
            let diag_sheen = 1.0 + (0.45 - ((nx - 0.35).powi(2) + (ny - 0.32).powi(2))).clamp(-0.26, 0.22) * 0.45;
            let brush = (hash2(px as i32 / 7, py as i32) - 0.5) * 9.0 + streak_row * 0.45;
            let l = vert_light * diag_sheen;
            let r = (212.0 * l + brush).clamp(0.0, 255.0) as u8;
            let g = (182.0 * l + brush * 0.88).clamp(0.0, 255.0) as u8;
            let b = (112.0 * l + brush * 0.56).clamp(0.0, 255.0) as u8;
            c.set_rgb(px as i32, py as i32, [r, g, b]);
        }
    }
    // Deep chamfered solid brass perimeter bevel
    draw_chamfer_frame(c, 0.0, 0.0, w, h, 7.0 * s, [252.0, 234.0, 174.0], [98.0, 74.0, 32.0], 3.2 * s, true);

    match kind {
        LayoutKind::Flat | LayoutKind::Horiz => {
            // 4 corner slotted solid brass screws
            draw_slotted_screw(c, 13.0 * s, 13.0 * s, 5.5 * s, 0.72);
            draw_slotted_screw(c, w - 13.0 * s, 13.0 * s, 5.5 * s, -0.68);
            draw_slotted_screw(c, 13.0 * s, 139.0 * s, 5.5 * s, -0.52);
            draw_slotted_screw(c, w - 13.0 * s, 139.0 * s, 5.5 * s, 0.85);

            if kind == LayoutKind::Flat {
                // Big knurled solid brass circular bezel with 4 tiny N/E/S/W screws (cx=86, cy=76)
                draw_knurled_ring(c, 86.0 * s, 76.0 * s, 54.0 * s, 42.5 * s, 96, [198.0, 168.0, 102.0]);
                for &(ax, ay) in &[(0.0, -48.2), (48.2, 0.0), (0.0, 48.2), (-48.2, 0.0)] {
                    draw_slotted_screw(c, (86.0 + ax) * s, (76.0 + ay) * s, 2.4 * s, 0.6);
                }
                // Riveted brass IMU · PRECISION plaque top-right
                draw_brass_plaque(c, 168.0 * s, 18.0 * s, 114.0 * s, 20.0 * s, s);
                // Recessed oxidized bronze digital display (158..294, 48..106)
                draw_lcd_housing(c, 158.0 * s, 48.0 * s, 136.0 * s, 58.0 * s, 6.0 * s, [64.0, 48.0, 28.0], s);
                // Engraved AUTO/mode brass plaque bottom-right
                draw_brass_plaque(c, 232.0 * s, 116.0 * s, 58.0 * s, 18.0 * s, s);
            } else {
                // X Horiz: Riveted brass plaque top-center, recessed horizontal brass trough, bronze LCD bottom-left, knurled mini bullseye bottom-right
                draw_brass_plaque(c, 102.0 * s, 8.0 * s, 116.0 * s, 18.0 * s, s);
                draw_milled_cavity(c, 28.0 * s, 34.0 * s, 264.0 * s, 46.0 * s, 10.0 * s, [142.0, 116.0, 62.0], s);
                draw_lcd_housing(c, 34.0 * s, 90.0 * s, 166.0 * s, 46.0 * s, 6.0 * s, [64.0, 48.0, 28.0], s);
                draw_knurled_ring(c, 248.0 * s, 113.0 * s, 25.0 * s, 19.0 * s, 52, [198.0, 168.0, 102.0]);
            }
        }
        LayoutKind::Vert => {
            for &(sx, sy) in &[
                (13.0 * s, 13.0 * s),
                (w - 13.0 * s, 13.0 * s),
                (13.0 * s, 278.0 * s),
                (w - 13.0 * s, 278.0 * s),
            ] {
                draw_slotted_screw(c, sx, sy, 4.8 * s, 0.65);
            }
            draw_brass_plaque(c, 28.0 * s, 26.0 * s, 114.0 * s, 20.0 * s, s);
            draw_milled_cavity(c, 16.0 * s, 58.0 * s, 138.0 * s, 54.0 * s, 9.0 * s, [142.0, 116.0, 62.0], s);
            draw_lcd_housing(c, 18.0 * s, 124.0 * s, 134.0 * s, 58.0 * s, 6.0 * s, [64.0, 48.0, 28.0], s);
            draw_knurled_ring(c, 85.0 * s, 232.0 * s, 32.5 * s, 25.0 * s, 64, [198.0, 168.0, 102.0]);
        }
    }
}

// --- STYLE 3: CNC MACHINED AEROSPACE 6061 SILVER ALUMINUM ---
fn bake_aluminum(c: &mut Canvas, kind: LayoutKind) {
    let (w, h) = (c.w as f32, c.h as f32);
    let s = 2.0;

    // 1. Hairline-brushed raw 6061 aerospace silver billet aluminum
    let horiz_brush = kind != LayoutKind::Vert;
    draw_brushed_metal_rect(c, 0.0, 0.0, w, h, 0.0, horiz_brush, [198.0, 203.0, 210.0]);
    // Sharp bright 45-degree CNC milled perimeter chamfer
    draw_chamfer_frame(c, 0.0, 0.0, w, h, 7.0 * s, [246.0, 250.0, 255.0], [88.0, 94.0, 104.0], 3.4 * s, true);

    let tick_col = [56.0, 62.0, 70.0];
    match kind {
        LayoutKind::Flat | LayoutKind::Horiz => {
            // Laser-engraved precision millimeter ruler ticks along top & bottom edges!
            let mut x = 28;
            while x <= 292 {
                let major = (x - 28) % 20 == 0;
                let mid = (x - 28) % 10 == 0;
                let len = if major { 8.0 } else if mid { 5.5 } else { 3.2 };
                draw_line_aa(c, x as f32 * s, 3.0 * s, x as f32 * s, (3.0 + len) * s, 0.8 * s, tick_col, 0.85);
                draw_line_aa(c, x as f32 * s, 149.0 * s, x as f32 * s, (149.0 - len) * s, 0.8 * s, tick_col, 0.85);
                x += 4;
            }
            // 4 recessed stainless steel hex socket bolts
            for &(sx, sy) in &[
                (13.0 * s, 13.0 * s),
                (w - 13.0 * s, 13.0 * s),
                (13.0 * s, 139.0 * s),
                (w - 13.0 * s, 139.0 * s),
            ] {
                draw_hex_screw(c, sx, sy, 5.2 * s);
            }

            if kind == LayoutKind::Flat {
                // Deeply milled circular aluminum pocket left (cx=80, cy=76, r=47)
                draw_circle_bezel(c, 80.0 * s, 76.0 * s, 48.0 * s, 41.5 * s, [232.0, 236.0, 242.0], [72.0, 78.0, 88.0]);
                // Recessed dark CNC OLED readout right (144..294, 38..112)
                draw_lcd_housing(c, 144.0 * s, 38.0 * s, 150.0 * s, 74.0 * s, 6.0 * s, [118.0, 124.0, 134.0], s);
            } else {
                // X Horiz: Laser-etched IMU left, mini cobalt bullseye (cx=72, cy=76), deeply milled center cavity (98..216), OLED right (224..298)
                draw_circle_bezel(c, 72.0 * s, 76.0 * s, 19.5 * s, 15.0 * s, [232.0, 236.0, 242.0], [72.0, 78.0, 88.0]);
                draw_milled_cavity(c, 98.0 * s, 42.0 * s, 118.0 * s, 68.0 * s, 9.0 * s, [168.0, 174.0, 184.0], s);
                draw_lcd_housing(c, 222.0 * s, 44.0 * s, 76.0 * s, 64.0 * s, 6.0 * s, [118.0, 124.0, 134.0], s);
            }
        }
        LayoutKind::Vert => {
            // Precision vertical millimeter ticks along left & right edges
            let mut y = 28;
            while y <= 264 {
                let major = (y - 28) % 20 == 0;
                let mid = (y - 28) % 10 == 0;
                let len = if major { 7.0 } else if mid { 4.8 } else { 2.8 };
                draw_line_aa(c, 3.0 * s, y as f32 * s, (3.0 + len) * s, y as f32 * s, 0.8 * s, tick_col, 0.82);
                draw_line_aa(c, w - 3.0 * s, y as f32 * s, w - (3.0 + len) * s, y as f32 * s, 0.8 * s, tick_col, 0.82);
                y += 4;
            }
            for &(sx, sy) in &[
                (13.0 * s, 13.0 * s),
                (w - 13.0 * s, 13.0 * s),
                (13.0 * s, 278.0 * s),
                (w - 13.0 * s, 278.0 * s),
            ] {
                draw_hex_screw(c, sx, sy, 4.8 * s);
            }
            // Deeply milled transverse cobalt plumb vial trough (18..152, 54..114)
            draw_milled_cavity(c, 18.0 * s, 54.0 * s, 134.0 * s, 60.0 * s, 9.0 * s, [168.0, 174.0, 184.0], s);
            // Recessed CNC OLED panel (20..150, 126..186)
            draw_lcd_housing(c, 20.0 * s, 126.0 * s, 130.0 * s, 60.0 * s, 6.0 * s, [118.0, 124.0, 134.0], s);
            // Lower circular cobalt bullseye pocket (85, 232, r=28)
            draw_circle_bezel(c, 85.0 * s, 232.0 * s, 29.0 * s, 23.0 * s, [232.0, 236.0, 242.0], [72.0, 78.0, 88.0]);
        }
    }
}

// --- STYLE 4: MATTE 2x2 TWILL WOVEN CARBON FIBER & DARK TITANIUM ---
fn bake_carbon(c: &mut Canvas, kind: LayoutKind) {
    let (w, h) = (c.w as f32, c.h as f32);
    let s = 2.0;

    // 1. Dark anodized titanium outer bezel + authentic 2x2 twill woven matte carbon fiber core
    for py in 0..c.h {
        let ny = py as f32 / h;
        for px in 0..c.w {
            let nx = px as f32 / w;
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let in_plate = sdf_round_rect(fx - w * 0.5, fy - h * 0.5, w * 0.5 - 6.0 * s, h * 0.5 - 6.0 * s, 5.0 * s) < 0.0;
            if !in_plate {
                // Gunmetal dark titanium perimeter frame
                let grad = 1.06 - ny * 0.30;
                let grain = (hash2(px as i32, py as i32) - 0.5) * 6.0;
                let v = (58.0 * grad + grain).clamp(20.0, 96.0) as u8;
                c.set_rgb(px as i32, py as i32, [v, v + 1, (v as i32 + 4).min(255) as u8]);
            } else {
                // Authentic 2x2 twill carbon fiber weave (6x6 SSAA cell = crisp 3x3 final px weave)
                let cell_x = px / 6;
                let cell_y = py / 6;
                let u = (px % 6) as f32 / 6.0;
                let v = (py % 6) as f32 / 6.0;
                let warp = (cell_x + cell_y) % 4 < 2;
                let fiber = if warp {
                    let ridge = (u * PI).sin();
                    let micro = 0.92 + 0.08 * (v * PI * 3.0).sin();
                    (28.0 + ridge * 34.0) * micro
                } else {
                    let ridge = (v * PI).sin();
                    let micro = 0.92 + 0.08 * (u * PI * 3.0).sin();
                    (15.0 + ridge * 21.0) * micro
                };
                // Broad top-left clearcoat sheen across the woven panel
                let sheen = 1.15 - ((nx - 0.32).powi(2) * 0.45 + (ny - 0.28).powi(2) * 0.45);
                let val = (fiber * sheen).clamp(10.0, 94.0) as u8;
                c.set_rgb(px as i32, py as i32, [val, val, (val as i32 + 3).min(255) as u8]);
            }
        }
    }

    draw_chamfer_frame(c, 0.0, 0.0, w, h, 7.0 * s, [118.0, 122.0, 130.0], [12.0, 13.0, 16.0], 2.2 * s, true);
    draw_chamfer_frame(c, 6.0 * s, 6.0 * s, w - 12.0 * s, h - 12.0 * s, 5.0 * s, [18.0, 20.0, 24.0], [92.0, 96.0, 104.0], 1.2 * s, false);

    let vermilion = [224.0, 74.0, 34.0];
    match kind {
        LayoutKind::Flat | LayoutKind::Horiz => {
            // 4 corner dark titanium hex bolts on the outer frame
            for &(sx, sy) in &[
                (11.0 * s, 11.0 * s),
                (w - 11.0 * s, 11.0 * s),
                (11.0 * s, 141.0 * s),
                (w - 11.0 * s, 141.0 * s),
            ] {
                draw_hex_screw(c, sx, sy, 4.4 * s);
            }
            // Vermilion-orange laser perimeter ruler ticks
            let mut x = 66;
            while x <= 254 {
                let major = (x - 66) % 16 == 0;
                let len = if major { 6.5 } else { 3.2 };
                draw_line_aa(c, x as f32 * s, 8.0 * s, x as f32 * s, (8.0 + len) * s, 0.8 * s, vermilion, 0.86);
                x += 4;
            }
            let mut y = 34;
            while y <= 130 {
                let major = (y - 34) % 16 == 0;
                let len = if major { 5.8 } else { 3.0 };
                draw_line_aa(c, 8.0 * s, y as f32 * s, (8.0 + len) * s, y as f32 * s, 0.8 * s, vermilion, 0.82);
                draw_line_aa(c, w - 8.0 * s, y as f32 * s, w - (8.0 + len) * s, y as f32 * s, 0.8 * s, vermilion, 0.82);
                y += 4;
            }
            // Glowing orange optical pilot LED top-left
            draw_circle_bezel(c, 24.0 * s, 22.0 * s, 4.4 * s, 2.7 * s, [110.0, 114.0, 120.0], [18.0, 20.0, 24.0]);
            draw_glow_orb(c, 24.0 * s, 22.0 * s, 2.5 * s, [255.0, 112.0, 34.0], [255.0, 226.0, 174.0]);

            if kind == LayoutKind::Flat {
                // Big knurled dark titanium bezel left (cx=86, cy=84, r=46)
                draw_knurled_ring(c, 86.0 * s, 84.0 * s, 47.0 * s, 39.5 * s, 88, [96.0, 100.0, 108.0]);
                // Glossy jet-black OLED display right (150..294, 42..118)
                draw_lcd_housing(c, 150.0 * s, 42.0 * s, 144.0 * s, 76.0 * s, 6.0 * s, [76.0, 80.0, 88.0], s);
            } else {
                // Milled bright-silver parabolic reflector bay upper-center (74..246, 28..80)
                draw_recessed_bezel(c, 74.0 * s, 28.0 * s, 172.0 * s, 52.0 * s, 7.0 * s, [164.0, 170.0, 178.0], [92.0, 96.0, 104.0], s);
                draw_milled_cavity(c, 79.0 * s, 33.0 * s, 162.0 * s, 42.0 * s, 5.0 * s, [186.0, 192.0, 200.0], s);
                // Knurled mini cyan bullseye bottom-left (cx=72, cy=116, r=24)
                draw_knurled_ring(c, 72.0 * s, 116.0 * s, 24.5 * s, 19.0 * s, 56, [96.0, 100.0, 108.0]);
                // Glossy OLED bottom-right (136..294, 92..140)
                draw_lcd_housing(c, 136.0 * s, 92.0 * s, 158.0 * s, 48.0 * s, 6.0 * s, [76.0, 80.0, 88.0], s);
            }
        }
        LayoutKind::Vert => {
            for &(sx, sy) in &[
                (11.0 * s, 11.0 * s),
                (w - 11.0 * s, 11.0 * s),
                (11.0 * s, 280.0 * s),
                (w - 11.0 * s, 280.0 * s),
            ] {
                draw_hex_screw(c, sx, sy, 4.4 * s);
            }
            let mut y = 32;
            while y <= 262 {
                let major = (y - 32) % 16 == 0;
                let len = if major { 5.5 } else { 2.8 };
                draw_line_aa(c, 8.0 * s, y as f32 * s, (8.0 + len) * s, y as f32 * s, 0.8 * s, vermilion, 0.82);
                draw_line_aa(c, w - 8.0 * s, y as f32 * s, w - (8.0 + len) * s, y as f32 * s, 0.8 * s, vermilion, 0.82);
                y += 4;
            }
            draw_circle_bezel(c, 26.0 * s, 28.0 * s, 4.2 * s, 2.5 * s, [110.0, 114.0, 120.0], [18.0, 20.0, 24.0]);
            draw_glow_orb(c, 26.0 * s, 28.0 * s, 2.3 * s, [255.0, 112.0, 34.0], [255.0, 226.0, 174.0]);

            // Bright silver milled transverse reflector bay (20..150, 50..112)
            draw_recessed_bezel(c, 20.0 * s, 50.0 * s, 130.0 * s, 62.0 * s, 7.0 * s, [164.0, 170.0, 178.0], [92.0, 96.0, 104.0], s);
            draw_milled_cavity(c, 25.0 * s, 55.0 * s, 120.0 * s, 52.0 * s, 5.0 * s, [186.0, 192.0, 200.0], s);
            // Glossy OLED panel (20..150, 124..186)
            draw_lcd_housing(c, 20.0 * s, 124.0 * s, 130.0 * s, 62.0 * s, 6.0 * s, [76.0, 80.0, 88.0], s);
            // Lower knurled mini cyan bullseye (cx=85, cy=236, r=30)
            draw_knurled_ring(c, 85.0 * s, 236.0 * s, 30.5 * s, 24.0 * s, 64, [96.0, 100.0, 108.0]);
        }
    }
}

// ============================================================================
//  60 FPS DYNAMIC COMPOSITING — 5 CONSISTENT STYLES x 3 XYZ ORIENTATIONS
// ============================================================================

// --- STYLE 0: WOOD ---
fn draw_dynamic_wood_flat(c: &mut Canvas, state: &LevelState, pal: &VialPalette) {
    draw_bullseye(c, 84.0, 76.0, 40.0, state.bubble_2d[0], state.bubble_2d[1], Some(state.micro_2d), pal);
    draw_text_embossed_centered(c, 219, 24, "IMU · WALNUT", [42.0, 28.0, 12.0], [244.0, 222.0, 166.0], 1);

    draw_lcd_glass_sheen(c, 152.0, 50.0, 130.0, 52.0, 4.0);
    draw_text_crisp(c, 158, 59, "X", [236.0, 188.0, 104.0], 1);
    draw_7seg_with_ghost(c, 171.0, 55.0, &fmt_angle_signed(state.primary_deg), 15.0, [252.0, 232.0, 178.0], [64.0, 48.0, 26.0]);
    draw_text_crisp(c, 158, 82, "Y", [236.0, 188.0, 104.0], 1);
    draw_7seg_with_ghost(c, 171.0, 78.0, &fmt_angle_signed(state.secondary_deg), 15.0, [252.0, 224.0, 158.0], [64.0, 48.0, 26.0]);

    draw_circle_bezel(c, 162.0, 126.0, 7.2, 5.2, [204.0, 174.0, 106.0], [64.0, 46.0, 18.0]);
    draw_jewel_led(c, 162.0, 126.0, 4.8, state.is_level);
    draw_text_crisp(
        c,
        174,
        123,
        if state.held { "HOLD" } else if state.zero_active { "ZERO" } else { "LEVEL" },
        if state.is_level { [112.0, 255.0, 146.0] } else { [218.0, 192.0, 146.0] },
        1,
    );
    draw_text_embossed_centered(c, 257, 123, state.setting.label(), [42.0, 28.0, 12.0], [240.0, 218.0, 162.0], 1);
}

fn draw_dynamic_wood_horiz(c: &mut Canvas, state: &LevelState, pal: &VialPalette) {
    draw_text_embossed_centered(c, 160, 16, "IMU · WALNUT", [42.0, 28.0, 12.0], [244.0, 222.0, 166.0], 1);
    draw_horiz_vial(c, 39.0, 58.0, 128.0, 34.0, state.bubble_1d, state.bubble_1d_vel, pal, true, true);
    draw_bullseye(c, 197.0, 75.0, 12.5, state.bubble_1d * 0.85, (state.secondary_deg / 18.0).clamp(-0.85, 0.85), None, pal);

    draw_lcd_glass_sheen(c, 222.0, 48.0, 66.0, 54.0, 4.0);
    draw_7seg_lcd_angle(c, 226.0, 54.0, state.primary_deg, 17.5, [252.0, 232.0, 178.0], [64.0, 48.0, 26.0]);
    draw_text_crisp(c, 228, 78, &format!("P {}", fmt_angle_signed_short(state.secondary_deg)), [214.0, 188.0, 142.0], 1);
    draw_jewel_led(c, 236.0, 93.0, 4.0, state.is_level);
    draw_text_crisp(
        c,
        245,
        90,
        if state.held { "HOLD" } else if state.zero_active { "ZERO" } else { "LEVEL" },
        if state.is_level { [112.0, 255.0, 146.0] } else { [186.0, 164.0, 126.0] },
        1,
    );
}

fn draw_dynamic_wood_vert(c: &mut Canvas, state: &LevelState, pal: &VialPalette) {
    draw_text_embossed_centered(c, 85, 34, "IMU · PLUMB", [42.0, 28.0, 12.0], [244.0, 222.0, 166.0], 1);
    draw_horiz_vial(c, 25.0, 71.0, 120.0, 32.0, state.bubble_1d, state.bubble_1d_vel, pal, true, true);

    draw_lcd_glass_sheen(c, 22.0, 130.0, 126.0, 48.0, 4.0);
    draw_7seg_with_ghost(c, 30.0, 137.0, &fmt_angle_signed(state.primary_deg), 20.0, [252.0, 232.0, 178.0], [64.0, 48.0, 26.0]);
    draw_jewel_led(c, 34.0, 168.0, 4.2, state.is_level);
    draw_text_crisp(
        c,
        44,
        165,
        if state.held { "HOLD" } else if state.is_level { "PLUMB" } else { "TILT" },
        if state.is_level { [112.0, 255.0, 146.0] } else { [204.0, 180.0, 138.0] },
        1,
    );
    draw_text_crisp(c, 108, 165, state.setting.label(), [236.0, 198.0, 124.0], 1);

    draw_bullseye(c, 85.0, 228.0, 23.5, state.bubble_1d * 0.85, (state.secondary_deg / 18.0).clamp(-0.85, 0.85), None, pal);
}

// --- STYLE 1: TOOL PLASTIC (with Authentic Reflective Monochrome Grey-Green Hardware LCD!) ---
fn draw_dynamic_plastic_flat(c: &mut Canvas, state: &LevelState, pal: &VialPalette) {
    draw_bullseye(c, 84.0, 78.0, 40.0, state.bubble_2d[0], state.bubble_2d[1], Some(state.micro_2d), pal);

    // Reflective monochrome LCD (148..280, 42..100): dark ink segments + faint unlit ghost segments
    draw_text_crisp(c, 154, 53, "X", [34.0, 42.0, 34.0], 1);
    draw_7seg_with_ghost(c, 168.0, 49.0, &fmt_angle_signed(state.primary_deg), 17.5, [22.0, 28.0, 22.0], [122.0, 132.0, 118.0]);
    draw_text_crisp(c, 154, 80, "Y", [34.0, 42.0, 34.0], 1);
    draw_7seg_with_ghost(c, 168.0, 76.0, &fmt_angle_signed(state.secondary_deg), 17.5, [22.0, 28.0, 22.0], [122.0, 132.0, 118.0]);

    // LED & status indicator on charcoal ABS bay below LCD
    draw_jewel_led(c, 160.0, 119.0, 4.4, state.is_level);
    draw_text_crisp(
        c,
        170,
        116,
        if state.held { "HOLD" } else if state.zero_active { "ZERO" } else { "LEVEL" },
        if state.is_level { [110.0, 255.0, 138.0] } else { [164.0, 170.0, 178.0] },
        1,
    );
    draw_mode_pill(c, 236, 113, state.setting.label(), [238.0, 196.0, 40.0]);
}

fn draw_dynamic_plastic_horiz(c: &mut Canvas, state: &LevelState, pal: &VialPalette) {
    draw_text_embossed_centered(c, 59, 41, "IMU", [186.0, 192.0, 198.0], [22.0, 24.0, 28.0], 1);
    draw_bullseye(c, 59.0, 88.0, 16.0, state.bubble_1d * 0.85, (state.secondary_deg / 18.0).clamp(-0.85, 0.85), None, pal);

    draw_horiz_vial(c, 94.0, 58.0, 108.0, 36.0, state.bubble_1d, state.bubble_1d_vel, pal, false, true);

    // Reflective monochrome grey-green LCD right (218..284, 46..94)
    draw_7seg_lcd_angle(c, 222.0, 54.0, state.primary_deg, 18.5, [22.0, 28.0, 22.0], [122.0, 132.0, 118.0]);
    draw_text_crisp(c, 224, 80, &format!("P {}", fmt_angle_signed_short(state.secondary_deg)), [38.0, 46.0, 38.0], 1);

    // Emerald LEVEL LED mounted in ABS housing below LCD
    draw_jewel_led(c, 228.0, 113.0, 4.4, state.is_level);
    draw_text_crisp(
        c,
        238,
        110,
        if state.held { "HOLD" } else if state.zero_active { "ZERO" } else { "LEVEL" },
        if state.is_level { [110.0, 255.0, 138.0] } else { [164.0, 170.0, 178.0] },
        1,
    );
}

fn draw_dynamic_plastic_vert(c: &mut Canvas, state: &LevelState, pal: &VialPalette) {
    draw_text_embossed_centered(c, 85, 40, "IMU · PLUMB", [198.0, 204.0, 212.0], [20.0, 22.0, 26.0], 1);
    draw_horiz_vial(c, 26.0, 74.0, 118.0, 34.0, state.bubble_1d, state.bubble_1d_vel, pal, false, true);

    // Reflective monochrome grey-green LCD (28..142, 134..184)
    draw_7seg_with_ghost(c, 35.0, 141.0, &fmt_angle_signed(state.primary_deg), 21.0, [22.0, 28.0, 22.0], [122.0, 132.0, 118.0]);
    draw_text_crisp(c, 34, 171, &format!("LEAN {}", fmt_angle_signed_short(state.secondary_deg)), [38.0, 46.0, 38.0], 1);

    // Emerald LED & status right beside mini bullseye
    draw_jewel_led(c, 34.0, 201.0, 4.2, state.is_level);
    draw_text_crisp(
        c,
        44,
        198,
        if state.held { "HOLD" } else if state.is_level { "PLUMB" } else { "TILT" },
        if state.is_level { [110.0, 255.0, 138.0] } else { [168.0, 174.0, 182.0] },
        1,
    );
    draw_mode_pill(c, 102, 195, state.setting.label(), [238.0, 196.0, 40.0]);
    draw_bullseye(c, 85.0, 234.0, 21.0, state.bubble_1d * 0.85, (state.secondary_deg / 18.0).clamp(-0.85, 0.85), None, pal);
}

// --- STYLE 2: SOLID BRASS ---
fn draw_dynamic_brass_flat(c: &mut Canvas, state: &LevelState, pal: &VialPalette) {
    draw_bullseye(c, 86.0, 76.0, 42.0, state.bubble_2d[0], state.bubble_2d[1], Some(state.micro_2d), pal);
    draw_text_embossed_centered(c, 225, 24, "IMU·PRECISION", [44.0, 32.0, 14.0], [246.0, 224.0, 168.0], 1);

    draw_lcd_glass_sheen(c, 162.0, 52.0, 128.0, 50.0, 4.0);
    draw_text_crisp(c, 167, 61, "X", [208.0, 192.0, 152.0], 1);
    draw_7seg_with_ghost(c, 179.0, 57.0, &fmt_angle_signed(state.primary_deg), 15.0, [248.0, 242.0, 222.0], [54.0, 46.0, 36.0]);
    draw_text_crisp(c, 167, 84, "Y", [208.0, 192.0, 152.0], 1);
    draw_7seg_with_ghost(c, 179.0, 80.0, &fmt_angle_signed(state.secondary_deg), 15.0, [248.0, 242.0, 222.0], [54.0, 46.0, 36.0]);

    draw_circle_bezel(c, 174.0, 125.0, 7.2, 5.2, [198.0, 168.0, 102.0], [66.0, 50.0, 22.0]);
    draw_jewel_led(c, 174.0, 125.0, 4.8, state.is_level);
    draw_text_embossed(
        c,
        186,
        122,
        if state.held { "HOLD" } else if state.zero_active { "ZERO" } else { "LEVEL" },
        [44.0, 32.0, 14.0],
        [238.0, 218.0, 160.0],
        1,
    );
    draw_text_embossed_centered(c, 261, 122, state.setting.label(), [44.0, 32.0, 14.0], [240.0, 220.0, 164.0], 1);
}

fn draw_dynamic_brass_horiz(c: &mut Canvas, state: &LevelState, pal: &VialPalette) {
    draw_text_embossed_centered(c, 160, 13, "IMU·PRECISION", [44.0, 32.0, 14.0], [246.0, 224.0, 168.0], 1);
    draw_horiz_vial(c, 34.0, 40.0, 252.0, 34.0, state.bubble_1d, state.bubble_1d_vel, pal, true, true);

    draw_lcd_glass_sheen(c, 38.0, 94.0, 158.0, 38.0, 4.0);
    draw_7seg_with_ghost(c, 46.0, 102.0, &fmt_angle_signed(state.primary_deg), 20.5, [248.0, 242.0, 222.0], [54.0, 48.0, 38.0]);
    draw_text_crisp(c, 136, 99, &format!("P {}", fmt_angle_signed_short(state.secondary_deg)), [198.0, 182.0, 144.0], 1);
    draw_jewel_led(c, 144.0, 121.0, 4.6, state.is_level);
    draw_text_crisp(
        c,
        154,
        118,
        if state.held { "HOLD" } else if state.is_level { "LEVEL" } else { state.setting.label() },
        if state.is_level { [112.0, 255.0, 148.0] } else { [204.0, 188.0, 146.0] },
        1,
    );

    draw_bullseye(c, 248.0, 113.0, 18.5, state.bubble_1d * 0.85, (state.secondary_deg / 18.0).clamp(-0.85, 0.85), None, pal);
}

fn draw_dynamic_brass_vert(c: &mut Canvas, state: &LevelState, pal: &VialPalette) {
    draw_text_embossed_centered(c, 85, 32, "IMU · PLUMB", [44.0, 32.0, 14.0], [246.0, 224.0, 168.0], 1);
    draw_horiz_vial(c, 22.0, 68.0, 126.0, 34.0, state.bubble_1d, state.bubble_1d_vel, pal, true, true);

    draw_lcd_glass_sheen(c, 22.0, 128.0, 126.0, 50.0, 4.0);
    draw_7seg_with_ghost(c, 30.0, 136.0, &fmt_angle_signed(state.primary_deg), 20.5, [248.0, 242.0, 222.0], [54.0, 48.0, 38.0]);
    draw_jewel_led(c, 34.0, 168.0, 4.4, state.is_level);
    draw_text_crisp(
        c,
        44,
        165,
        if state.held { "HOLD" } else if state.is_level { "PLUMB" } else { "TILT" },
        if state.is_level { [112.0, 255.0, 148.0] } else { [196.0, 180.0, 142.0] },
        1,
    );
    draw_text_crisp(c, 110, 165, state.setting.label(), [216.0, 190.0, 132.0], 1);

    draw_bullseye(c, 85.0, 232.0, 24.5, state.bubble_1d * 0.85, (state.secondary_deg / 18.0).clamp(-0.85, 0.85), None, pal);
}

// --- STYLE 3: CNC SILVER ALUMINUM ---
fn draw_dynamic_aluminum_flat(c: &mut Canvas, state: &LevelState, pal: &VialPalette) {
    draw_bullseye(c, 80.0, 76.0, 41.0, state.bubble_2d[0], state.bubble_2d[1], Some(state.micro_2d), pal);

    draw_lcd_glass_sheen(c, 148.0, 42.0, 142.0, 66.0, 4.0);
    draw_text_crisp(c, 155, 51, "X", [122.0, 206.0, 255.0], 1);
    draw_7seg_with_ghost(c, 169.0, 47.0, &fmt_angle_signed(state.primary_deg), 16.0, [244.0, 250.0, 255.0], [34.0, 46.0, 60.0]);
    draw_text_crisp(c, 155, 75, "Y", [122.0, 206.0, 255.0], 1);
    draw_7seg_with_ghost(c, 169.0, 71.0, &fmt_angle_signed(state.secondary_deg), 16.0, [224.0, 244.0, 255.0], [34.0, 46.0, 60.0]);

    draw_jewel_led(c, 162.0, 99.0, 4.2, state.is_level);
    draw_text_crisp(
        c,
        172,
        96,
        if state.held { "HOLD" } else if state.zero_active { "ZERO" } else { "LEVEL" },
        if state.is_level { [92.0, 255.0, 144.0] } else { [156.0, 174.0, 192.0] },
        1,
    );
    draw_mode_pill(c, 244, 93, state.setting.label(), [96.0, 196.0, 255.0]);
    draw_text_embossed_centered(c, 219, 122, "IMU · 6061 CNC", [42.0, 48.0, 56.0], [242.0, 246.0, 252.0], 1);
}

fn draw_dynamic_aluminum_horiz(c: &mut Canvas, state: &LevelState, pal: &VialPalette) {
    draw_text_embossed_centered(c, 34, 72, "IMU", [36.0, 42.0, 50.0], [244.0, 248.0, 254.0], 1);
    draw_bullseye(c, 72.0, 76.0, 14.5, state.bubble_1d * 0.85, (state.secondary_deg / 18.0).clamp(-0.85, 0.85), None, pal);
    draw_horiz_vial(c, 102.0, 58.0, 110.0, 36.0, state.bubble_1d, state.bubble_1d_vel, pal, true, true);

    draw_lcd_glass_sheen(c, 226.0, 48.0, 68.0, 56.0, 4.0);
    draw_7seg_lcd_angle(c, 231.0, 54.0, state.primary_deg, 18.0, [244.0, 250.0, 255.0], [34.0, 46.0, 60.0]);
    draw_text_crisp(c, 232, 79, &format!("P {}", fmt_angle_signed_short(state.secondary_deg)), [164.0, 194.0, 218.0], 1);
    draw_jewel_led(c, 240.0, 94.0, 4.2, state.is_level);
    draw_text_crisp(
        c,
        249,
        91,
        if state.held { "HOLD" } else if state.zero_active { "ZERO" } else { "LEVEL" },
        if state.is_level { [92.0, 255.0, 144.0] } else { [146.0, 164.0, 182.0] },
        1,
    );
}

fn draw_dynamic_aluminum_vert(c: &mut Canvas, state: &LevelState, pal: &VialPalette) {
    draw_text_embossed_centered(c, 85, 32, "IMU · PLUMB", [36.0, 42.0, 50.0], [244.0, 248.0, 254.0], 1);
    draw_horiz_vial(c, 22.0, 66.0, 126.0, 36.0, state.bubble_1d, state.bubble_1d_vel, pal, true, true);

    draw_lcd_glass_sheen(c, 24.0, 130.0, 122.0, 52.0, 4.0);
    draw_7seg_with_ghost(c, 32.0, 137.0, &fmt_angle_signed(state.primary_deg), 20.5, [244.0, 250.0, 255.0], [34.0, 46.0, 60.0]);
    draw_jewel_led(c, 34.0, 171.0, 4.2, state.is_level);
    draw_text_crisp(
        c,
        44,
        168,
        if state.held { "HOLD" } else if state.is_level { "PLUMB" } else { "TILT" },
        if state.is_level { [92.0, 255.0, 144.0] } else { [152.0, 170.0, 188.0] },
        1,
    );
    draw_mode_pill(c, 102, 165, state.setting.label(), [96.0, 196.0, 255.0]);

    draw_bullseye(c, 85.0, 232.0, 22.5, state.bubble_1d * 0.85, (state.secondary_deg / 18.0).clamp(-0.85, 0.85), None, pal);
}

// --- STYLE 4: 2x2 TWILL CARBON FIBER ---
fn draw_dynamic_carbon_flat(c: &mut Canvas, state: &LevelState, pal: &VialPalette) {
    draw_text_crisp(c, 34, 19, "IMU", [228.0, 232.0, 238.0], 1);
    draw_bullseye(c, 86.0, 84.0, 39.0, state.bubble_2d[0], state.bubble_2d[1], Some(state.micro_2d), pal);

    draw_lcd_glass_sheen(c, 154.0, 46.0, 136.0, 68.0, 4.0);
    draw_text_crisp(c, 160, 56, "X", [234.0, 88.0, 42.0], 1);
    draw_7seg_with_ghost(c, 174.0, 52.0, &fmt_angle_signed(state.primary_deg), 16.0, [248.0, 252.0, 255.0], [28.0, 36.0, 40.0]);
    draw_text_crisp(c, 160, 80, "Y", [68.0, 232.0, 222.0], 1);
    draw_7seg_with_ghost(c, 174.0, 76.0, &fmt_angle_signed(state.secondary_deg), 16.0, [226.0, 250.0, 248.0], [28.0, 36.0, 40.0]);

    draw_jewel_led(c, 166.0, 105.0, 4.2, state.is_level);
    draw_text_crisp(
        c,
        176,
        102,
        if state.held { "HOLD" } else if state.zero_active { "ZERO" } else { "LEVEL" },
        if state.is_level { [82.0, 255.0, 148.0] } else { [146.0, 158.0, 168.0] },
        1,
    );
    draw_mode_pill(c, 244, 99, state.setting.label(), [232.0, 84.0, 40.0]);
}

fn draw_dynamic_carbon_horiz(c: &mut Canvas, state: &LevelState, pal: &VialPalette) {
    draw_text_crisp(c, 34, 19, "IMU", [228.0, 232.0, 238.0], 1);
    // Floating sapphire cyan vial inside bright silver milled reflector housing (83..237, 38..70)
    draw_horiz_vial(c, 83.0, 38.0, 154.0, 32.0, state.bubble_1d, state.bubble_1d_vel, pal, true, true);

    draw_bullseye(c, 72.0, 116.0, 18.5, state.bubble_1d * 0.85, (state.secondary_deg / 18.0).clamp(-0.85, 0.85), None, pal);

    draw_lcd_glass_sheen(c, 140.0, 96.0, 150.0, 40.0, 4.0);
    draw_7seg_with_ghost(c, 149.0, 104.0, &fmt_angle_signed(state.primary_deg), 20.0, [248.0, 252.0, 255.0], [28.0, 36.0, 40.0]);
    draw_text_crisp(c, 232, 102, &format!("P {}", fmt_angle_signed_short(state.secondary_deg)), [156.0, 174.0, 184.0], 1);
    draw_jewel_led(c, 240.0, 124.0, 4.2, state.is_level);
    draw_text_crisp(
        c,
        249,
        121,
        if state.held { "HOLD" } else if state.zero_active { "ZERO" } else { "LEVEL" },
        if state.is_level { [82.0, 255.0, 148.0] } else { [136.0, 148.0, 158.0] },
        1,
    );
}

fn draw_dynamic_carbon_vert(c: &mut Canvas, state: &LevelState, pal: &VialPalette) {
    draw_text_crisp(c, 38, 25, "IMU · PLUMB", [228.0, 232.0, 238.0], 1);
    draw_horiz_vial(c, 28.0, 64.0, 114.0, 34.0, state.bubble_1d, state.bubble_1d_vel, pal, true, true);

    draw_lcd_glass_sheen(c, 24.0, 128.0, 122.0, 54.0, 4.0);
    draw_7seg_with_ghost(c, 32.0, 136.0, &fmt_angle_signed(state.primary_deg), 20.5, [248.0, 252.0, 255.0], [28.0, 36.0, 40.0]);
    draw_jewel_led(c, 34.0, 170.0, 4.2, state.is_level);
    draw_text_crisp(
        c,
        44,
        167,
        if state.held { "HOLD" } else if state.is_level { "PLUMB" } else { "TILT" },
        if state.is_level { [82.0, 255.0, 148.0] } else { [146.0, 158.0, 168.0] },
        1,
    );
    draw_mode_pill(c, 102, 164, state.setting.label(), [232.0, 84.0, 40.0]);

    draw_bullseye(c, 85.0, 236.0, 23.5, state.bubble_1d * 0.85, (state.secondary_deg / 18.0).clamp(-0.85, 0.85), None, pal);
}

// ============================================================================
//  PHOTOREALISTIC GLASS VIAL & REFRACTIVE BUBBLE ENGINE (ANALYTICAL AA)
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn draw_horiz_vial(
    c: &mut Canvas,
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
    bubble_pos: f32,
    bubble_vel: f32,
    pal: &VialPalette,
    with_ticks: bool,
    with_ferrules: bool,
) {
    let ferrule_w = if with_ferrules { (w * 0.072).clamp(6.5, 11.5) } else { 0.0 };
    let gx0 = x0 + ferrule_w;
    let gx1 = x0 + w - ferrule_w;
    let gw = (gx1 - gx0).max(20.0);
    let cy = y0 + h * 0.5;
    let half_h = h * 0.5;

    let bubble_hw = (gw * 0.145).clamp(11.0, 21.0) * (1.0 + bubble_vel.abs().min(1.5) * 0.05);
    let bubble_hh = (half_h * 0.52).clamp(6.0, 10.5);
    let travel = (gw * 0.5 - bubble_hw - 3.0).max(4.0);
    let bx = (gx0 + gx1) * 0.5 + bubble_pos.clamp(-1.0, 1.0) * travel;
    let by = cy - half_h * 0.17;

    // 1. Soft caustic light spill onto milled cavity behind/below glass tube
    let spill_y = y0 + h + 5.0;
    let sy_min = (y0 - 5.0).floor() as i32;
    let sy_max = (y0 + h + 13.0).ceil() as i32;
    let sx_min = (gx0 - 4.0).floor() as i32;
    let sx_max = (gx1 + 4.0).ceil() as i32;
    for py in sy_min..=sy_max {
        let dy = (py as f32 - spill_y) / 11.0;
        if dy.abs() > 1.3 {
            continue;
        }
        for px in sx_min..=sx_max {
            let dx = (px as f32 - bx) / (bubble_hw * 2.1);
            let d2 = dx * dx + dy * dy;
            if d2 < 1.2 {
                let glow = (1.0 - d2 / 1.2).powi(2) * 0.28;
                c.add_glow(px, py, pal.caustic, glow);
            }
        }
    }

    // 2. Cylindrical glass tube interior + refractive fluid + meniscus air bubble
    let r_end = (half_h * 0.36).min(7.0);
    let gcx = (gx0 + gx1) * 0.5;
    let ghw = gw * 0.5;
    for py in (y0.floor() as i32 - 1)..=(y0 + h).ceil() as i32 + 1 {
        let fy = py as f32 + 0.5;
        let v = ((fy - cy) / half_h).clamp(-1.0, 1.0);
        for px in (gx0.floor() as i32 - 1)..=(gx1.ceil() as i32 + 1) {
            let fx = px as f32 + 0.5;
            let dist_tube = sdf_round_rect(fx - gcx, fy - cy, ghw, half_h, r_end);
            if dist_tube > 1.0 {
                continue;
            }
            let cov = smoothstep(0.8, -0.8, dist_tube);
            let u = ((fx - gcx) / ghw).clamp(-1.0, 1.0);

            let caustic_band = (-((v - 0.44) / 0.42).powi(2)).exp();
            let near_bubble = (-((fx - bx) / (bubble_hw * 1.9)).powi(2)).exp();
            let top_dark = smoothstep(-0.2, -0.98, v);
            let bot_dark = smoothstep(0.68, 1.0, v);
            let end_meniscus = smoothstep(0.80, 1.0, u.abs());

            let mut col = lerp3(pal.fluid_mid, pal.fluid_bright, (caustic_band * (0.55 + 0.35 * near_bubble)).clamp(0.0, 1.0));
            col = lerp3(col, pal.fluid_dark, (top_dark * 0.68 + bot_dark * 0.52 + end_meniscus * 0.58).clamp(0.0, 0.88));

            let sd_shad = sdf_round_rect(fx - bx, fy - (by + bubble_hh * 0.85), bubble_hw * 0.92, bubble_hh * 0.52, bubble_hh * 0.50);
            if sd_shad < 3.5 {
                let s_alpha = smoothstep(3.5, -1.0, sd_shad) * 0.34;
                col = lerp3(col, pal.fluid_dark, s_alpha);
            }

            let db = sdf_round_rect(fx - bx, fy - by, bubble_hw, bubble_hh, bubble_hh);
            if db < 1.2 {
                let b_cov = smoothstep(1.0, -0.7, db);
                let bv = ((fy - by) / bubble_hh).clamp(-1.0, 1.0);
                let bu = ((fx - bx) / bubble_hw).clamp(-1.0, 1.0);

                let mut bcol = lerp3(pal.fluid_mid, pal.bubble_core, (0.48 + 0.45 * (bv * 0.5 + 0.5)).clamp(0.0, 1.0));
                let rim = smoothstep(-2.4, -0.25, db);
                bcol = lerp3(bcol, pal.bubble_rim, rim * 0.82);
                let inner_glow = (-((db + 2.3) / 1.1).powi(2)).exp() * smoothstep(-0.1, 0.8, bv);
                bcol = lerp3(bcol, [255.0, 255.0, 245.0], inner_glow * 0.65);
                let spec_y = -((bv + 0.52) / 0.24).powi(2);
                let spec_x = -((bu + 0.10) / 0.62).powi(2);
                let spec = (spec_y + spec_x).exp();
                bcol = lerp3(bcol, [255.0, 255.0, 255.0], (spec * 0.92).clamp(0.0, 0.95));

                col = lerp3(col, bcol, b_cov);
            }

            let glass_top = (-((v + 0.63) / 0.14).powi(2)).exp() * (1.0 - end_meniscus * 0.7);
            let glass_top_fine = (-((v + 0.66) / 0.055).powi(2)).exp() * (1.0 - end_meniscus * 0.5);
            let glass_bot = (-((v - 0.78) / 0.09).powi(2)).exp() * 0.32;
            col = lerp3(col, [255.0, 255.0, 255.0], (glass_top * 0.42 + glass_top_fine * 0.48 + glass_bot).clamp(0.0, 0.88));

            let outline = smoothstep(-1.4, -0.1, dist_tube);
            col = lerp3(col, [14.0, 18.0, 16.0], outline * 0.68);

            c.blend(px, py, col, cov);
        }
    }

    // 3. Etched calibration rings & precision graduation marks OVER the moving bubble
    let ring_off = bubble_hw + 2.2;
    for &rx in &[gcx - ring_off, gcx + ring_off] {
        draw_vial_ring_v(c, rx, y0 + 1.0, y0 + h - 1.0, pal.ring_col);
    }
    if with_ticks {
        let step = (gw * 0.055).clamp(5.0, 9.0);
        for i in -7..=7 {
            let tx = gcx + i as f32 * step;
            if tx <= gx0 + 4.0 || tx >= gx1 - 4.0 || (tx - (gcx - ring_off)).abs() < 1.8 || (tx - (gcx + ring_off)).abs() < 1.8 {
                continue;
            }
            let tall = i == 0 || i % 3 == 0;
            let hh = if tall { h * 0.26 } else { h * 0.14 };
            draw_line_aa(c, tx, cy - hh, tx, cy + hh, 0.75, pal.ring_col, 0.72);
        }
    }

    // 4. Machined metallic/knurled end ferrules
    if with_ferrules {
        draw_ferrule_v(c, x0, y0 - 1.5, ferrule_w + 1.5, h + 3.0, pal.ferrule_light, pal.ferrule_dark, pal.knurled_ferrules);
        draw_ferrule_v(c, gx1 - 1.5, y0 - 1.5, ferrule_w + 1.5, h + 3.0, pal.ferrule_light, pal.ferrule_dark, pal.knurled_ferrules);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_bullseye(
    c: &mut Canvas,
    cx: f32,
    cy: f32,
    radius: f32,
    bx_norm: f32,
    by_norm: f32,
    micro: Option<[f32; 2]>,
    pal: &VialPalette,
) {
    let bubble_r = (radius * 0.255).max(4.0);
    let travel = (radius - bubble_r - (radius * 0.065).max(2.5)).max(2.0);
    let bx = cx + bx_norm * travel;
    let by = cy + by_norm * travel;
    let scale_k = (radius / 44.0).max(0.6);

    if radius >= 30.0 {
        let gx = cx + radius * 0.45;
        let gy = cy + radius * 0.96;
        let rx = radius * 0.50;
        let ry = radius * 0.30;
        for py in (gy - ry) as i32..=(gy + ry) as i32 {
            for px in (gx - rx) as i32..=(gx + rx) as i32 {
                let d2 = ((px as f32 - gx) / rx).powi(2) + ((py as f32 - gy) / ry).powi(2);
                if d2 < 1.0 {
                    c.add_glow(px, py, pal.caustic, (1.0 - d2).powi(2) * 0.24);
                }
            }
        }
    }

    let x0 = (cx - radius - 2.0).floor() as i32;
    let x1 = (cx + radius + 2.0).ceil() as i32;
    let y0 = (cy - radius - 2.0).floor() as i32;
    let y1 = (cy + radius + 2.0).ceil() as i32;

    let micro_pos = micro.map(|m| {
        (
            cx + m[0] * (radius - 5.0 * scale_k),
            cy + m[1] * (radius - 5.0 * scale_k),
            (radius * 0.068).max(2.2),
        )
    });

    for py in y0..=y1 {
        let fy = py as f32 + 0.5;
        let dy = fy - cy;
        for px in x0..=x1 {
            let fx = px as f32 + 0.5;
            let dx = fx - cx;
            let d = dx.hypot(dy);
            if d > radius + 1.0 {
                continue;
            }
            let cov = smoothstep(radius + 0.8, radius - 0.8, d);
            let nr = (d / radius).clamp(0.0, 1.0);

            let light_dir = (dx * 0.55 + dy * 0.72) / radius;
            let center_glow = (1.0 - nr * nr).clamp(0.0, 1.0);
            let mut col = lerp3(pal.fluid_mid, pal.fluid_bright, (center_glow * 0.72 + light_dir * 0.25).clamp(0.0, 1.0));
            let rim_shade = smoothstep(0.68, 1.0, nr) * (0.62 - light_dir * 0.28).clamp(0.25, 0.92);
            col = lerp3(col, pal.fluid_dark, rim_shade);
            let deep_edge = smoothstep(0.90, 1.0, nr);
            col = lerp3(col, [18.0, 26.0, 18.0], deep_edge * 0.65);

            let ds = (fx - (bx + 2.0)).hypot(fy - (by + 2.5));
            if ds < bubble_r * 1.25 {
                let s_a = smoothstep(bubble_r * 1.25, bubble_r * 0.3, ds) * 0.26;
                col = lerp3(col, pal.fluid_dark, s_a);
            }

            let db = (fx - bx).hypot(fy - by);
            if db < bubble_r + 1.0 {
                let b_cov = smoothstep(bubble_r + 0.7, bubble_r - 0.7, db);
                let bnr = (db / bubble_r).clamp(0.0, 1.0);
                let bdx = (fx - bx) / bubble_r;
                let bdy = (fy - by) / bubble_r;

                let mut bcol = lerp3(col, pal.bubble_core, (0.42 + 0.32 * ((bdx + bdy) * 0.35 + 0.5)).clamp(0.0, 0.88));
                let rim = smoothstep(0.68, 0.96, bnr);
                bcol = lerp3(bcol, pal.bubble_rim, rim * 0.86);
                let inner_ring = (-((bnr - 0.76) / 0.11).powi(2)).exp() * (0.45 + 0.45 * ((bdx + bdy) * 0.5 + 0.3).clamp(0.0, 1.0));
                bcol = lerp3(bcol, [255.0, 255.0, 250.0], inner_ring * 0.72);
                let spec_d = (bdx + 0.36).hypot(bdy + 0.38);
                let spec = (-(spec_d / 0.32).powi(2)).exp();
                bcol = lerp3(bcol, [255.0, 255.0, 255.0], (spec * 0.95).clamp(0.0, 0.96));

                col = lerp3(col, bcol, b_cov);
            }

            if let Some((mx, my, mr)) = micro_pos {
                let dm = (fx - mx).hypot(fy - my);
                if dm < mr + 0.8 {
                    let m_cov = smoothstep(mr + 0.6, mr - 0.5, dm);
                    let mnr = (dm / mr).clamp(0.0, 1.0);
                    let mut mcol = lerp3(pal.bubble_core, pal.bubble_rim, smoothstep(0.55, 0.95, mnr) * 0.85);
                    let mspec = (-(((fx - mx) / mr + 0.32).hypot((fy - my) / mr + 0.32) / 0.45).powi(2)).exp();
                    mcol = lerp3(mcol, [255.0, 255.0, 255.0], mspec * 0.9);
                    col = lerp3(col, mcol, m_cov);
                }
            }

            let sx = dx / radius;
            let sy = dy / radius;
            let dome_arc = (-((nr - 0.76) / 0.14).powi(2)).exp()
                * smoothstep(0.25, -0.78, sx * 0.72 + sy * 0.72);
            let dome_rim_br = (-((nr - 0.90) / 0.06).powi(2)).exp()
                * smoothstep(-0.1, 0.85, sx * 0.7 + sy * 0.7)
                * 0.32;
            col = lerp3(col, [255.0, 255.0, 255.0], (dome_arc * 0.46 + dome_rim_br).clamp(0.0, 0.65));

            c.blend(px, py, col, cov);
        }
    }

    let ring_w = (0.9 * scale_k).clamp(0.85, 2.4);
    let r1 = bubble_r + 1.3 * scale_k;
    draw_circle_outline_aa(c, cx, cy, r1, ring_w, pal.ring_col, 0.88);
    if radius >= 22.0 {
        draw_circle_outline_aa(c, cx, cy, radius * 0.56, ring_w * 0.85, pal.ring_col, 0.75);
    }
    if radius >= 36.0 {
        draw_circle_outline_aa(c, cx, cy, radius * 0.82, ring_w * 0.78, pal.ring_col, 0.62);
    }
    draw_line_aa(c, cx - radius + 2.0 * scale_k, cy, cx + radius - 2.0 * scale_k, cy, ring_w * 0.82, pal.ring_col, 0.74);
    draw_line_aa(c, cx, cy - radius + 2.0 * scale_k, cx, cy + radius - 2.0 * scale_k, ring_w * 0.82, pal.ring_col, 0.74);

    if radius >= 28.0 {
        let steps = if radius >= 40.0 { 5 } else { 3 };
        let spacing = (radius - 4.0 * scale_k) / (steps as f32 + 0.5);
        for i in 1..=steps {
            let off = i as f32 * spacing;
            let tl = if i % 2 == 0 { 2.8 * scale_k } else { 1.8 * scale_k };
            for &sign in &[-1.0_f32, 1.0_f32] {
                draw_line_aa(c, cx + sign * off, cy - tl, cx + sign * off, cy + tl, ring_w * 0.75, pal.ring_col, 0.68);
                draw_line_aa(c, cx - tl, cy + sign * off, cx + tl, cy + sign * off, ring_w * 0.75, pal.ring_col, 0.68);
            }
        }
    }
}

// ============================================================================
//  TACTILE SOFTKEY BAR, JEWEL LED, LCD SHEEN & 7-SEGMENT RENDERER
// ============================================================================

fn draw_softkey_bar(c: &mut Canvas, style: usize, state: &LevelState, sound_on: bool) {
    let (bg, sep, key_bg, txt_dim, txt_hi, accent) = match style % STYLE_COUNT {
        // 0: Wood (dark walnut-bronze strip)
        0 => ([38.0, 26.0, 16.0], [78.0, 56.0, 34.0], [52.0, 36.0, 22.0], [186.0, 162.0, 126.0], [250.0, 232.0, 182.0], [244.0, 186.0, 62.0]),
        // 1: Plastic (matte black rubber bar + yellow accent)
        1 => ([22.0, 23.0, 26.0], [46.0, 48.0, 52.0], [34.0, 36.0, 40.0], [158.0, 162.0, 168.0], [240.0, 244.0, 248.0], [240.0, 194.0, 34.0]),
        // 2: Brass (oxidized bronze + emerald/brass highlight)
        2 => ([42.0, 31.0, 20.0], [82.0, 64.0, 42.0], [56.0, 42.0, 26.0], [188.0, 168.0, 130.0], [248.0, 230.0, 178.0], [126.0, 232.0, 120.0]),
        // 3: Aluminum (dark anodized charcoal + cobalt-ice accent)
        3 => ([34.0, 38.0, 44.0], [72.0, 78.0, 88.0], [46.0, 52.0, 60.0], [168.0, 178.0, 190.0], [244.0, 250.0, 255.0], [92.0, 196.0, 255.0]),
        // 4: Carbon (stealth dark titanium + vermilion accent)
        _ => ([20.0, 21.0, 25.0], [52.0, 54.0, 60.0], [30.0, 32.0, 38.0], [152.0, 158.0, 166.0], [240.0, 244.0, 248.0], [232.0, 82.0, 38.0]),
    };

    let auto_lbl = match state.setting {
        OrientationSetting::Auto => "Auto",
        OrientationSetting::Flat => "Flat",
        OrientationSetting::Horiz => "Horiz",
        OrientationSetting::Vert => "Vert",
    };
    let snd_lbl = if sound_on { "Sound" } else { "Mute" };

    if c.w == 320 {
        fill_rect(c, 0, 152, 320, 18, bg);
        fill_rect(c, 0, 152, 320, 1, sep);
        let items: [(&str, &str, bool); 5] = [
            ("4", "Style", false),
            ("5", auto_lbl, state.setting != OrientationSetting::Auto),
            ("6", "Zero", state.zero_active),
            ("7", "Hold", state.held),
            ("8", snd_lbl, sound_on),
        ];
        let cell_w = 64;
        for (idx, (num, label, active)) in items.iter().enumerate() {
            let x0 = idx as i32 * cell_w;
            if idx > 0 {
                fill_rect(c, x0, 155, 1, 12, sep);
            }
            if *active {
                draw_round_box(c, x0 as f32 + 3.0, 154.0, cell_w as f32 - 6.0, 14.0, 3.0, key_bg, accent, 0.58);
            }
            let total_w = (1 + 1 + label.len()) as i32 * 6 - 1;
            let tx = x0 + (cell_w - total_w) / 2;
            draw_text_crisp(c, tx, 158, num, if *active { accent } else { txt_dim }, 1);
            draw_text_crisp(c, tx + 9, 158, label, if *active { txt_hi } else { txt_dim }, 1);
        }
    } else {
        fill_rect(c, 0, 291, 170, 29, bg);
        fill_rect(c, 0, 291, 170, 1, sep);

        let row1: [(&str, &str, bool); 3] = [
            ("4", "Style", false),
            ("5", auto_lbl, state.setting != OrientationSetting::Auto),
            ("6", "Zero", state.zero_active),
        ];
        for (i, (num, label, active)) in row1.iter().enumerate() {
            let x0 = 3 + i as i32 * 55;
            draw_round_box(c, x0 as f32, 293.0, 53.0, 12.0, 2.5, key_bg, if *active { accent } else { sep }, 0.72);
            let short = if label.len() > 5 { &label[..5] } else { label };
            let tx = x0 + (53 - ((short.len() as i32 + 1) * 6 + 2)) / 2;
            draw_text_crisp(c, tx, 296, num, if *active { accent } else { txt_dim }, 1);
            draw_text_crisp(c, tx + 8, 296, short, if *active { txt_hi } else { txt_dim }, 1);
        }

        let row2: [(&str, &str, bool); 2] = [
            ("7", "Hold", state.held),
            ("8", snd_lbl, sound_on),
        ];
        for (i, (num, label, active)) in row2.iter().enumerate() {
            let x0 = 11 + i as i32 * 76;
            draw_round_box(c, x0 as f32, 307.0, 72.0, 11.5, 2.5, key_bg, if *active { accent } else { sep }, 0.72);
            let tx = x0 + (72 - ((label.len() as i32 + 1) * 6 + 3)) / 2;
            draw_text_crisp(c, tx, 309, num, if *active { accent } else { txt_dim }, 1);
            draw_text_crisp(c, tx + 9, 309, label, if *active { txt_hi } else { txt_dim }, 1);
        }
    }
}

fn draw_toast(c: &mut Canvas, style: usize, msg: &str) {
    let accent = match style % STYLE_COUNT {
        0 => [246.0, 190.0, 72.0],
        1 => [242.0, 198.0, 42.0],
        2 => [226.0, 196.0, 124.0],
        3 => [96.0, 196.0, 255.0],
        _ => [64.0, 232.0, 218.0],
    };
    let text_w = msg.chars().count() as i32 * 6;
    let pw = (text_w + 18).min(c.w as i32 - 12);
    let px = (c.w as i32 - pw) / 2;
    let py = 6;
    draw_round_box(c, px as f32, py as f32, pw as f32, 16.0, 5.0, [14.0, 16.0, 20.0], accent, 0.92);
    draw_text_crisp(c, px + (pw - text_w) / 2, py + 5, msg, [244.0, 248.0, 252.0], 1);
}

fn draw_mode_pill(c: &mut Canvas, x: i32, y: i32, text: &str, col: [f32; 3]) {
    let pw = (text.len() as i32 * 6 + 8).max(30);
    draw_round_box(c, x as f32, y as f32, pw as f32, 12.0, 3.0, [18.0, 22.0, 26.0], col, 0.72);
    draw_text_crisp(c, x + 4, y + 3, text, col, 1);
}

fn draw_jewel_led(c: &mut Canvas, cx: f32, cy: f32, r: f32, lit: bool) {
    if lit {
        let hr = r * 2.7;
        for py in (cy - hr) as i32..=(cy + hr) as i32 {
            for px in (cx - hr) as i32..=(cx + hr) as i32 {
                let d = (px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy);
                if d < hr {
                    let g = (1.0 - d / hr).powi(2) * 0.55;
                    c.add_glow(px, py, [48.0, 255.0, 108.0], g);
                }
            }
        }
    }
    for py in (cy - r - 1.0) as i32..=(cy + r + 1.0) as i32 {
        for px in (cx - r - 1.0) as i32..=(cx + r + 1.0) as i32 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let d = dx.hypot(dy);
            if d > r + 0.8 {
                continue;
            }
            let cov = smoothstep(r + 0.7, r - 0.6, d);
            let nr = (d / r).clamp(0.0, 1.0);
            let mut col = if lit {
                let core = (1.0 - nr * nr).clamp(0.0, 1.0);
                lerp3([12.0, 124.0, 44.0], [118.0, 255.0, 148.0], core)
            } else {
                lerp3([16.0, 34.0, 22.0], [32.0, 68.0, 42.0], 1.0 - nr)
            };
            let spec = (-((dx / r + 0.34).hypot(dy / r + 0.34) / 0.32).powi(2)).exp();
            col = lerp3(col, [255.0, 255.0, 255.0], spec * if lit { 0.96 } else { 0.45 });
            let rim = smoothstep(0.76, 1.0, nr);
            col = lerp3(col, [8.0, 22.0, 12.0], rim * 0.7);
            c.blend(px, py, col, cov);
        }
    }
}

fn draw_lcd_glass_sheen(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    for py in y.floor() as i32..=(y + h).ceil() as i32 {
        for px in x.floor() as i32..=(x + w).ceil() as i32 {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let d = sdf_round_rect(fx - cx, fy - cy, w * 0.5, h * 0.5, r);
            if d > 0.0 {
                continue;
            }
            let u = (fx - x) / w;
            let v = (fy - y) / h;
            let diag = 0.78 - (u * 0.62 + v * 0.78);
            if diag > 0.0 {
                let a = (0.04 + diag * 0.09).min(0.11);
                c.blend(px, py, [216.0, 232.0, 248.0], a);
            }
        }
    }
}

/// Fixed-slot Stabila/Bosch LCD readout with faint leading unlit `8` ghost digit when |deg| < 10.
fn draw_7seg_lcd_angle(
    c: &mut Canvas,
    x: f32,
    y: f32,
    deg: f32,
    digit_h: f32,
    lit_col: [f32; 3],
    ghost_col: [f32; 3],
) {
    let digit_w = digit_h * 0.54;
    let thick = (digit_h * 0.135).clamp(1.7, 3.0);
    let step = digit_w + digit_h * 0.17;
    let d = if deg.abs() < 0.05 { 0.0 } else { deg.clamp(-99.9, 99.9) };
    let abs_d = d.abs();
    let mut cx = x;

    draw_7seg_digit(c, cx, y, digit_w, digit_h, thick, 0x7F, ghost_col, 0.30);
    if abs_d >= 10.0 {
        let tens = ((abs_d as u32) / 10) % 10;
        let ch = (b'0' + tens as u8) as char;
        draw_7seg_digit(c, cx, y, digit_w, digit_h, thick, seg_mask(ch), lit_col, 1.0);
    } else if d < 0.0 {
        let sw = (thick * 0.75).clamp(1.4, 2.2);
        draw_line_aa(c, cx + thick * 0.5, y + digit_h * 0.5, cx + digit_w - thick * 0.5, y + digit_h * 0.5, sw, lit_col, 1.0);
    }
    cx += step;

    let rest = format!("{:.1}°", abs_d % 10.0);
    draw_7seg_with_ghost(c, cx, y, &rest, digit_h, lit_col, ghost_col);
}

fn draw_7seg_with_ghost(
    c: &mut Canvas,
    x: f32,
    y: f32,
    text: &str,
    digit_h: f32,
    lit_col: [f32; 3],
    ghost_col: [f32; 3],
) {
    let digit_w = digit_h * 0.54;
    let thick = (digit_h * 0.135).clamp(1.7, 3.0);
    let mut cx = x;

    for ch in text.chars() {
        match ch {
            '0'..='9' => {
                draw_7seg_digit(c, cx, y, digit_w, digit_h, thick, 0x7F, ghost_col, 0.32);
                let mask = seg_mask(ch);
                draw_7seg_digit(c, cx, y, digit_w, digit_h, thick, mask, lit_col, 1.0);
                cx += digit_w + digit_h * 0.17;
            }
            '+' => {
                let mx = cx + digit_w * 0.42;
                let my = y + digit_h * 0.5;
                let arm = (digit_h * 0.19).max(2.6);
                let sw = (thick * 0.72).clamp(1.3, 2.2);
                draw_line_aa(c, mx - arm, my, mx + arm, my, sw, lit_col, 1.0);
                draw_line_aa(c, mx, my - arm, mx, my + arm, sw, lit_col, 1.0);
                cx += digit_w * 0.88;
            }
            '-' => {
                let mx = cx + digit_w * 0.42;
                let my = y + digit_h * 0.5;
                let arm = (digit_h * 0.19).max(2.6);
                let sw = (thick * 0.72).clamp(1.3, 2.2);
                draw_line_aa(c, mx - arm, my, mx + arm, my, sw, lit_col, 1.0);
                cx += digit_w * 0.88;
            }
            '.' => {
                draw_disk_aa(c, cx + thick * 0.35, y + digit_h - thick * 0.55, thick * 0.62, lit_col, 1.0);
                cx += thick * 1.45;
            }
            '°' => {
                let r = (digit_h * 0.14).clamp(2.0, 3.2);
                draw_circle_outline_aa(c, cx + r + 0.5, y + r + 0.5, r, (thick * 0.65).max(1.2), lit_col, 1.0);
                cx += r * 2.4;
            }
            _ => {
                cx += digit_w * 0.45;
            }
        }
    }
}

fn seg_mask(ch: char) -> u8 {
    match ch {
        '0' => 0b011_1111,
        '1' => 0b000_0110,
        '2' => 0b101_1011,
        '3' => 0b100_1111,
        '4' => 0b110_0110,
        '5' => 0b110_1101,
        '6' => 0b111_1101,
        '7' => 0b000_0111,
        '8' => 0b111_1111,
        '9' => 0b110_1111,
        _ => 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_7seg_digit(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, t: f32, mask: u8, col: [f32; 3], a: f32) {
    let half = h * 0.5;
    let gap = t * 0.55;
    if mask & (1 << 0) != 0 {
        draw_seg_h(c, x + gap, y + t * 0.5, w - gap * 2.0, t, col, a);
    }
    if mask & (1 << 3) != 0 {
        draw_seg_h(c, x + gap, y + h - t * 0.5, w - gap * 2.0, t, col, a);
    }
    if mask & (1 << 6) != 0 {
        draw_seg_h(c, x + gap, y + half, w - gap * 2.0, t, col, a);
    }
    if mask & (1 << 5) != 0 {
        draw_seg_v(c, x + t * 0.5, y + gap, half - gap * 1.5, t, col, a);
    }
    if mask & (1 << 1) != 0 {
        draw_seg_v(c, x + w - t * 0.5, y + gap, half - gap * 1.5, t, col, a);
    }
    if mask & (1 << 4) != 0 {
        draw_seg_v(c, x + t * 0.5, y + half + gap * 0.5, half - gap * 1.5, t, col, a);
    }
    if mask & (1 << 2) != 0 {
        draw_seg_v(c, x + w - t * 0.5, y + half + gap * 0.5, half - gap * 1.5, t, col, a);
    }
}

fn draw_seg_h(c: &mut Canvas, x0: f32, cy: f32, len: f32, t: f32, col: [f32; 3], a: f32) {
    if len <= 1.0 {
        return;
    }
    let hw = len * 0.5;
    let hh = t * 0.5;
    let cx = x0 + hw;
    for py in (cy - hh - 1.0) as i32..=(cy + hh + 1.0) as i32 {
        let dy = (py as f32 + 0.5 - cy).abs();
        if dy > hh + 0.8 {
            continue;
        }
        let max_dx = (hw - dy * 0.75).max(0.0);
        for px in (x0 - 1.0) as i32..=(x0 + len + 1.0) as i32 {
            let dx = (px as f32 + 0.5 - cx).abs();
            let dist = (dx - max_dx).max(dy - hh);
            let cov = smoothstep(0.75, -0.5, dist) * a;
            if cov > 0.01 {
                c.blend(px, py, col, cov);
            }
        }
    }
}

fn draw_seg_v(c: &mut Canvas, cx: f32, y0: f32, len: f32, t: f32, col: [f32; 3], a: f32) {
    if len <= 1.0 {
        return;
    }
    let hh = len * 0.5;
    let hw = t * 0.5;
    let cy = y0 + hh;
    for py in (y0 - 1.0) as i32..=(y0 + len + 1.0) as i32 {
        let dy = (py as f32 + 0.5 - cy).abs();
        if dy > hh + 0.8 {
            continue;
        }
        for px in (cx - hw - 1.0) as i32..=(cx + hw + 1.0) as i32 {
            let dx = (px as f32 + 0.5 - cx).abs();
            let max_dy = (hh - dx * 0.75).max(0.0);
            let dist = (dy - max_dy).max(dx - hw);
            let cov = smoothstep(0.75, -0.5, dist) * a;
            if cov > 0.01 {
                c.blend(px, py, col, cov);
            }
        }
    }
}

// ============================================================================
//  PHYSICAL MATERIALS, HARDWARE FASTENERS & CHASSIS PRIMITIVES
// ============================================================================

fn draw_walnut_body(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, horiz_grain: bool) {
    let x0 = x.max(0.0) as i32;
    let y0 = y.max(0.0) as i32;
    let x1 = (x + w).min(c.w as f32) as i32;
    let y1 = (y + h).min(c.h as f32) as i32;
    for py in y0..y1 {
        let ny = (py as f32 - y) / h.max(1.0);
        for px in x0..x1 {
            let nx = (px as f32 - x) / w.max(1.0);
            let (u, v) = if horiz_grain {
                (py as f32 * 0.28, px as f32 * 0.011)
            } else {
                (px as f32 * 0.28, py as f32 * 0.011)
            };
            let rings = (u + (v * 1.1).sin() * 1.6 + (v * 0.45 + u * 0.08).cos() * 1.1).sin();
            let streak = (hash2(
                if horiz_grain { px / 18 } else { px / 2 },
                if horiz_grain { py / 2 } else { py / 18 },
            ) - 0.5)
                * 18.0;
            let pore = (hash2(px / 2, py / 2) - 0.5) * 8.0;
            let studio = 1.07 - ((nx - 0.5).powi(2) * 0.22 + (ny - 0.36).powi(2) * 0.38);
            let r = ((104.0 + rings * 14.0 + streak + pore) * studio).clamp(32.0, 168.0) as u8;
            let g = ((66.0 + rings * 9.0 + streak * 0.65 + pore * 0.6) * studio).clamp(20.0, 112.0) as u8;
            let b = ((40.0 + rings * 5.0 + streak * 0.40 + pore * 0.3) * studio).clamp(12.0, 72.0) as u8;
            c.set_rgb(px, py, [r, g, b]);
        }
    }
}

fn draw_abs_deck(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, r: f32) {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    for py in (y as i32)..((y + h) as i32) {
        let ny = (py as f32 - y) / h;
        let grad = 1.06 - ny * 0.24;
        for px in (x as i32)..((x + w) as i32) {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let d = sdf_round_rect(fx - cx, fy - cy, w * 0.5, h * 0.5, r);
            if d > 0.8 {
                continue;
            }
            let grain = (hash2(px, py) - 0.5) * 7.5;
            let v = (52.0 * grad + grain).clamp(24.0, 88.0);
            c.blend(px, py, [v, v + 2.0, v + 5.0], smoothstep(0.7, -0.7, d));
        }
    }
}

fn draw_mono_lcd_housing(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, r: f32, s: f32) {
    // Deep recessed dark matte ABS bezel
    draw_recessed_bezel(c, x, y, w, h, r, [24.0, 26.0, 30.0], [88.0, 92.0, 98.0], s);
    let pad = 3.2 * s;
    let ix = x + pad;
    let iy = y + pad;
    let iw = w - pad * 2.0;
    let ih = h - pad * 2.0;
    let cx = ix + iw * 0.5;
    let cy = iy + ih * 0.5;
    for py in iy as i32..(iy + ih) as i32 {
        let ny = (py as f32 - iy) / ih;
        for px in ix as i32..(ix + iw) as i32 {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let d = sdf_round_rect(fx - cx, fy - cy, iw * 0.5, ih * 0.5, (r - 2.0 * s).max(2.0));
            if d > 0.8 {
                continue;
            }
            let cov = smoothstep(0.7, -0.7, d);
            // Authentic reflective green-grey monochrome LCD backing with subtle top inset shadow
            let inset = smoothstep(0.0, -6.0 * s, d);
            let top_shad = smoothstep(0.0, 0.22, ny);
            let shade = (0.74 + 0.26 * inset) * (0.86 + 0.14 * top_shad);
            let grain = (hash2(px, py) - 0.5) * 4.0;
            let col = [
                (160.0 * shade + grain).clamp(80.0, 200.0),
                (168.0 * shade + grain).clamp(86.0, 206.0),
                (152.0 * shade + grain).clamp(76.0, 192.0),
            ];
            c.blend(px, py, col, cov);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_chamfer_frame(
    c: &mut Canvas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    hi: [f32; 3],
    lo: [f32; 3],
    bw: f32,
    mask_outside: bool,
) {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let hw = w * 0.5;
    let hh = h * 0.5;
    for py in y.floor() as i32..(y + h).ceil() as i32 {
        for px in x.floor() as i32..(x + w).ceil() as i32 {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let d = sdf_round_rect(fx - cx, fy - cy, hw, hh, r);
            if d > 0.5 {
                if mask_outside {
                    c.blend(px, py, [8.0, 9.0, 11.0], smoothstep(0.0, 2.0, d));
                }
                continue;
            }
            if d > -bw {
                let t = smoothstep(-bw, 0.0, d);
                let lit = smoothstep(0.45, -0.45, (fy - cy) / hh + (fx - cx) / hw * 0.35);
                c.blend(px, py, lerp3(lo, hi, lit), t * 0.72);
            }
        }
    }
}

fn draw_rubber_bumper_side(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, left: bool, s: f32) {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    for py in (y as i32)..((y + h) as i32) {
        let ly = py as f32 - y;
        let rib = ((ly / (5.5 * s)) * PI * 2.0).sin();
        for px in (x as i32)..((x + w) as i32) {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let d = sdf_round_rect(fx - cx, fy - cy, w * 0.5, h * 0.5, 6.0 * s);
            if d > 1.0 {
                continue;
            }
            let cov = smoothstep(0.8, -0.8, d);
            let ux = (fx - x) / w;
            let curve = if left { 1.0 - (ux * 0.55) } else { 0.45 + ux * 0.55 };
            let grain = (hash2(px, py) - 0.5) * 6.0;
            let in_rib_zone = (ux > 0.14 && ux < 0.82 && ly > 8.0 * s && ly < h - 8.0 * s) as i32 as f32;
            let v = (34.0 * curve + in_rib_zone * rib * 11.0 + grain).clamp(12.0, 68.0);
            let edge_hi = smoothstep(-3.0 * s, -0.5 * s, d) * 10.0;
            c.blend(px, py, [v + edge_hi, v + edge_hi, v + 2.0 + edge_hi], cov);
        }
    }
}

fn draw_rubber_bumper_cap(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, top: bool, s: f32) {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    for py in (y as i32)..((y + h) as i32) {
        for px in (x as i32)..((x + w) as i32) {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let d = sdf_round_rect(fx - cx, fy - cy, w * 0.5, h * 0.5, 5.0 * s);
            if d > 1.0 {
                continue;
            }
            let cov = smoothstep(0.8, -0.8, d);
            let lx = fx - x;
            let rib = ((lx / (6.0 * s)) * PI * 2.0).sin();
            let uy = (fy - y) / h;
            let curve = if top { 1.0 - uy * 0.4 } else { 0.6 + uy * 0.4 };
            let in_rib = (lx > 10.0 * s && lx < w - 10.0 * s && uy > 0.2 && uy < 0.8) as i32 as f32;
            let v = (34.0 * curve + in_rib * rib * 10.0 + (hash2(px, py) - 0.5) * 5.0).clamp(12.0, 64.0);
            c.blend(px, py, [v, v, v + 2.0], cov);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_brushed_metal_rect(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, r: f32, horiz_brush: bool, tint: [f32; 3]) {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    for py in (y as i32)..((y + h) as i32) {
        let ny = (py as f32 - y) / h.max(1.0);
        let cyl = 1.08 - (ny - 0.35).powi(2) * 0.52;
        let row_n = (hash2(0, py) - 0.5) * 14.0;
        for px in (x as i32)..((x + w) as i32) {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let d = sdf_round_rect(fx - cx, fy - cy, w * 0.5, h * 0.5, r);
            if d > 1.0 {
                continue;
            }
            let cov = smoothstep(0.8, -0.8, d);
            let brush = if horiz_brush {
                (hash2(px / 8, py) - 0.5) * 13.0 + row_n * 0.45
            } else {
                (hash2(px, py / 8) - 0.5) * 13.0 + (hash2(px, 0) - 0.5) * 6.0
            };
            let col = [
                (tint[0] * cyl + brush).clamp(0.0, 255.0),
                (tint[1] * cyl + brush).clamp(0.0, 255.0),
                (tint[2] * cyl + brush).clamp(0.0, 255.0),
            ];
            c.blend(px, py, col, cov);
        }
    }
}

fn draw_milled_cavity(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, r: f32, base: [f32; 3], s: f32) {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    for py in (y - 3.0 * s) as i32..=(y + h + 3.0 * s) as i32 {
        for px in (x - 3.0 * s) as i32..=(x + w + 3.0 * s) as i32 {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let d = sdf_round_rect(fx - cx, fy - cy, w * 0.5, h * 0.5, r);
            if d > 2.5 * s {
                continue;
            }
            if d > 0.0 {
                let t = smoothstep(2.5 * s, 0.0, d);
                let bot = smoothstep(-0.35, 0.35, (fy - cy) / (h * 0.5));
                let rim_c = lerp3([42.0, 44.0, 48.0], [224.0, 228.0, 232.0], bot);
                c.blend(px, py, rim_c, t * 0.48);
            } else {
                let depth = smoothstep(0.0, -14.0 * s, d);
                let wall_shade = 0.42 + 0.58 * depth;
                let ny = (fy - y) / h;
                let top_cast = smoothstep(0.0, 0.28, ny);
                let brush = (hash2(px / 5, py) - 0.5) * 10.0;
                let k = wall_shade * (0.52 + 0.54 * top_cast);
                c.set_rgb(
                    px,
                    py,
                    [
                        (base[0] * k + brush).clamp(10.0, 235.0) as u8,
                        (base[1] * k + brush).clamp(10.0, 235.0) as u8,
                        (base[2] * k + brush).clamp(10.0, 235.0) as u8,
                    ],
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_recessed_bezel(
    c: &mut Canvas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    fill: [f32; 3],
    rim: [f32; 3],
    s: f32,
) {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    for py in (y - 2.0 * s) as i32..=(y + h + 2.0 * s) as i32 {
        for px in (x - 2.0 * s) as i32..=(x + w + 2.0 * s) as i32 {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let d = sdf_round_rect(fx - cx, fy - cy, w * 0.5, h * 0.5, r);
            if d > 1.8 * s {
                continue;
            }
            if d > 0.0 {
                let a = smoothstep(1.8 * s, 0.0, d) * 0.55;
                let bot = smoothstep(-0.35, 0.35, (fy - cy) / (h * 0.5));
                c.blend(px, py, lerp3([16.0, 18.0, 20.0], rim, bot), a);
            } else {
                let cov = smoothstep(0.6, -0.6, d);
                c.blend(px, py, fill, cov);
            }
        }
    }
}

fn draw_lcd_housing(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, r: f32, bezel_col: [f32; 3], s: f32) {
    draw_recessed_bezel(c, x, y, w, h, r, bezel_col, [186.0, 190.0, 196.0], s);
    let pad = 3.5 * s;
    let ix = x + pad;
    let iy = y + pad;
    let iw = w - pad * 2.0;
    let ih = h - pad * 2.0;
    let cx = ix + iw * 0.5;
    let cy = iy + ih * 0.5;
    for py in iy as i32..(iy + ih) as i32 {
        let ny = (py as f32 - iy) / ih;
        for px in ix as i32..(ix + iw) as i32 {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let d = sdf_round_rect(fx - cx, fy - cy, iw * 0.5, ih * 0.5, (r - 2.0 * s).max(2.0));
            if d > 0.8 {
                continue;
            }
            let cov = smoothstep(0.7, -0.7, d);
            let inner_shadow = smoothstep(0.0, -5.0 * s, d);
            let v = (14.0 + ny * 10.0) * (0.65 + 0.35 * inner_shadow);
            c.blend(px, py, [v, v + 2.0, v + 5.0], cov);
        }
    }
}

fn draw_brass_plaque(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, s: f32) {
    draw_round_box(c, x + 1.2 * s, y + 1.8 * s, w, h, 3.0 * s, [38.0, 28.0, 12.0], [38.0, 28.0, 12.0], 0.55);
    draw_brushed_metal_rect(c, x, y, w, h, 3.0 * s, true, [212.0, 184.0, 118.0]);
    draw_chamfer_frame(c, x, y, w, h, 3.0 * s, [248.0, 230.0, 174.0], [108.0, 84.0, 40.0], 1.3 * s, false);
    draw_rivet(c, x + 5.0 * s, y + h * 0.5, 1.9 * s, [224.0, 198.0, 134.0]);
    draw_rivet(c, x + w - 5.0 * s, y + h * 0.5, 1.9 * s, [224.0, 198.0, 134.0]);
}

fn draw_rivet(c: &mut Canvas, cx: f32, cy: f32, r: f32, base: [f32; 3]) {
    for py in (cy - r - 1.5) as i32..=(cy + r + 2.0) as i32 {
        for px in (cx - r - 1.5) as i32..=(cx + r + 2.0) as i32 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let d = dx.hypot(dy);
            if d > r + 1.2 {
                continue;
            }
            if d > r {
                c.blend(px, py, [18.0, 16.0, 12.0], smoothstep(r + 1.2, r, d) * 0.6);
                continue;
            }
            let light = (-(dx + dy) / (r * 1.8) + 0.6).clamp(0.25, 1.35);
            c.blend(
                px,
                py,
                [(base[0] * light).min(255.0), (base[1] * light).min(255.0), (base[2] * light).min(255.0)],
                smoothstep(r + 0.5, r - 0.5, d),
            );
        }
    }
}

fn draw_hex_screw(c: &mut Canvas, cx: f32, cy: f32, r: f32) {
    for py in (cy - r - 2.0) as i32..=(cy + r + 2.0) as i32 {
        for px in (cx - r - 2.0) as i32..=(cx + r + 2.0) as i32 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let d = dx.hypot(dy);
            if d > r + 1.5 {
                continue;
            }
            let cov = smoothstep(r + 1.3, r - 0.5, d);
            if d > r * 0.84 {
                let bot = smoothstep(-0.3, 0.3, dy / r);
                c.blend(px, py, lerp3([24.0, 26.0, 30.0], [186.0, 190.0, 196.0], bot), cov * 0.72);
                continue;
            }
            let hex = sdf_hex(dx, dy, r * 0.44);
            if hex < 0.0 {
                let k = (0.28 + (dx + dy) / (r * 3.0)).clamp(0.12, 0.48);
                c.blend(px, py, [22.0 * k * 2.2, 24.0 * k * 2.2, 28.0 * k * 2.2], 0.96);
            } else {
                let light = (0.75 - (dx * 0.45 + dy * 0.65) / r * 0.45).clamp(0.28, 1.25);
                c.blend(px, py, [86.0 * light, 88.0 * light, 94.0 * light], cov);
            }
        }
    }
}

fn draw_slotted_screw(c: &mut Canvas, cx: f32, cy: f32, r: f32, angle: f32) {
    let (sa, ca) = angle.sin_cos();
    for py in (cy - r - 2.0) as i32..=(cy + r + 2.0) as i32 {
        for px in (cx - r - 2.0) as i32..=(cx + r + 2.0) as i32 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let d = dx.hypot(dy);
            if d > r + 1.5 {
                continue;
            }
            if d > r {
                let a = smoothstep(r + 1.5, r, d) * 0.65;
                let bot = smoothstep(-0.3, 0.3, (dx + dy) / r);
                c.blend(px, py, lerp3([46.0, 34.0, 14.0], [240.0, 218.0, 152.0], bot), a);
                continue;
            }
            let cov = smoothstep(r + 0.4, r - 0.6, d);
            let rx = dx * ca + dy * sa;
            let ry = -dx * sa + dy * ca;
            let light = (0.95 - (dx * 0.55 + dy * 0.65) / r * 0.48).clamp(0.32, 1.35);
            let mut col = [
                (198.0 * light).min(255.0),
                (166.0 * light).min(255.0),
                (96.0 * light).min(255.0),
            ];
            let slot_hw = r * 0.17;
            if ry.abs() < slot_hw && rx.abs() < r * 0.88 {
                let s_t = smoothstep(slot_hw, slot_hw * 0.4, ry.abs());
                let slot_c = if ry > 0.0 { [92.0, 72.0, 34.0] } else { [34.0, 24.0, 10.0] };
                col = lerp3(col, slot_c, s_t * 0.94);
            }
            c.blend(px, py, col, cov);
        }
    }
}

fn draw_circle_bezel(
    c: &mut Canvas,
    cx: f32,
    cy: f32,
    r_out: f32,
    r_in: f32,
    light_col: [f32; 3],
    dark_col: [f32; 3],
) {
    let mid = (r_out + r_in) * 0.5;
    let half = (r_out - r_in) * 0.5;
    for py in (cy - r_out - 3.0) as i32..=(cy + r_out + 4.0) as i32 {
        for px in (cx - r_out - 3.0) as i32..=(cx + r_out + 4.0) as i32 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let d = dx.hypot(dy);
            if d > r_out + 3.0 || d < r_in - 1.0 {
                continue;
            }
            if d > r_out {
                let a = smoothstep(r_out + 3.0, r_out, d) * if dx + dy > 0.0 { 0.55 } else { 0.25 };
                c.blend(px, py, [10.0, 11.0, 13.0], a);
                continue;
            }
            let cov = smoothstep(r_out + 0.6, r_out - 0.6, d) * smoothstep(r_in - 0.6, r_in + 0.6, d);
            let prof = 1.0 - ((d - mid) / half).powi(2).clamp(0.0, 1.0);
            let ang_light = (0.55 - (dx * 0.6 + dy * 0.72) / r_out * 0.55).clamp(0.05, 1.0);
            let col = lerp3(dark_col, light_col, (prof * 0.45 + ang_light * 0.65).clamp(0.0, 1.0));
            c.blend(px, py, col, cov);
        }
    }
}

fn draw_knurled_ring(
    c: &mut Canvas,
    cx: f32,
    cy: f32,
    r_out: f32,
    r_in: f32,
    teeth: u32,
    base_col: [f32; 3],
) {
    let mid = (r_out + r_in) * 0.5;
    let half = (r_out - r_in) * 0.5;
    for py in (cy - r_out - 4.0) as i32..=(cy + r_out + 5.0) as i32 {
        for px in (cx - r_out - 4.0) as i32..=(cx + r_out + 5.0) as i32 {
            let dx = px as f32 + 0.5 - cx;
            let dy = py as f32 + 0.5 - cy;
            let d = dx.hypot(dy);
            if d > r_out + 4.0 || d < r_in - 1.0 {
                continue;
            }
            if d > r_out {
                let a = smoothstep(r_out + 4.0, r_out, d) * if dx + dy > 0.0 { 0.62 } else { 0.24 };
                c.blend(px, py, [12.0, 10.0, 8.0], a);
                continue;
            }
            let cov = smoothstep(r_out + 0.6, r_out - 0.6, d) * smoothstep(r_in - 0.6, r_in + 0.6, d);
            let theta = dy.atan2(dx);
            let tooth = (theta * teeth as f32).cos();
            let on_knurl = smoothstep(mid + half * 0.25, r_out - 0.5, d);
            let radial_slope = ((d - mid) / half).clamp(-1.0, 1.0);
            let light = (0.94 - (dx * 0.55 + dy * 0.68) / r_out * 0.48
                + (1.0 - radial_slope * radial_slope) * 0.16
                + on_knurl * tooth * 0.24)
                .clamp(0.22, 1.42);
            let col = [
                (base_col[0] * light).min(255.0),
                (base_col[1] * light).min(255.0),
                (base_col[2] * light).min(255.0),
            ];
            c.blend(px, py, col, cov);
        }
    }
}

fn draw_glow_orb(c: &mut Canvas, cx: f32, cy: f32, r: f32, outer: [f32; 3], core: [f32; 3]) {
    for py in (cy - r - 2.0) as i32..=(cy + r + 2.0) as i32 {
        for px in (cx - r - 2.0) as i32..=(cx + r + 2.0) as i32 {
            let d = (px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy);
            if d > r + 1.5 {
                continue;
            }
            let nr = (d / r).clamp(0.0, 1.0);
            let col = lerp3(core, outer, nr);
            c.blend(px, py, col, smoothstep(r + 1.2, r - 0.5, d));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_ferrule_v(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, light: [f32; 3], dark: [f32; 3], knurled: bool) {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    for py in y.floor() as i32..=(y + h).ceil() as i32 {
        let ny = ((py as f32 + 0.5 - y) / h).clamp(0.0, 1.0);
        let cyl = (-(ny - 0.34).powi(2) * 5.2).exp() * 0.85 + 0.15;
        for px in x.floor() as i32..=(x + w).ceil() as i32 {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let d = sdf_round_rect(fx - cx, fy - cy, w * 0.5, h * 0.5, 2.2);
            if d > 0.8 {
                continue;
            }
            let cov = smoothstep(0.7, -0.7, d);
            let edge = smoothstep(w * 0.5, w * 0.2, (fx - cx).abs());
            let knurl = if knurled && (fx - cx).abs() < w * 0.36 {
                ((fx * 2.2).sin() * (fy * 2.2).sin()) * 0.18
            } else {
                0.0
            };
            let col = lerp3(dark, light, (cyl * (0.65 + 0.35 * edge) + knurl).clamp(0.0, 1.0));
            c.blend(px, py, col, cov);
        }
    }
}

fn draw_vial_ring_v(c: &mut Canvas, rx: f32, y0: f32, y1: f32, col: [f32; 3]) {
    let cy = (y0 + y1) * 0.5;
    let hh = (y1 - y0) * 0.5;
    for py in y0 as i32..=y1 as i32 {
        let v = ((py as f32 - cy) / hh).abs();
        let a = (0.86 - v * 0.18).clamp(0.4, 0.92);
        c.blend(rx.floor() as i32, py, col, a);
        c.blend(rx.floor() as i32 + 1, py, col, a * 0.55);
    }
}

fn draw_groove_h(c: &mut Canvas, x0: f32, x1: f32, y: f32, s: f32) {
    let yi = y as i32;
    for px in x0 as i32..=x1 as i32 {
        for d in 0..(s.max(1.0) as i32) {
            c.blend(px, yi + d, [12.0, 13.0, 15.0], 0.62);
            c.blend(px, yi + d + s.max(1.0) as i32, [232.0, 234.0, 238.0], 0.26);
        }
    }
}

fn draw_groove_v(c: &mut Canvas, x: f32, y0: f32, y1: f32, s: f32) {
    let xi = x as i32;
    for py in y0 as i32..=y1 as i32 {
        for d in 0..(s.max(1.0) as i32) {
            c.blend(xi + d, py, [12.0, 13.0, 15.0], 0.62);
            c.blend(xi + d + s.max(1.0) as i32, py, [232.0, 234.0, 238.0], 0.24);
        }
    }
}

// ============================================================================
//  GEOMETRY, ANTI-ALIASED DRAWING & CRISP 5x7 FONT
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn draw_round_box(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, r: f32, fill: [f32; 3], border: [f32; 3], alpha: f32) {
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    for py in (y - 1.0) as i32..=(y + h + 1.0) as i32 {
        for px in (x - 1.0) as i32..=(x + w + 1.0) as i32 {
            let d = sdf_round_rect(px as f32 + 0.5 - cx, py as f32 + 0.5 - cy, w * 0.5, h * 0.5, r);
            if d > 0.9 {
                continue;
            }
            let cov = smoothstep(0.75, -0.5, d) * alpha;
            let is_border = smoothstep(-1.4, -0.2, d);
            let col = lerp3(fill, border, is_border);
            c.blend(px, py, col, cov);
        }
    }
}

fn fill_rect(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, col: [f32; 3]) {
    let rgb = [col[0] as u8, col[1] as u8, col[2] as u8];
    for py in y..(y + h) {
        for px in x..(x + w) {
            c.set_rgb(px, py, rgb);
        }
    }
}

fn draw_disk_aa(c: &mut Canvas, cx: f32, cy: f32, r: f32, col: [f32; 3], alpha: f32) {
    for py in (cy - r - 1.0) as i32..=(cy + r + 1.0) as i32 {
        for px in (cx - r - 1.0) as i32..=(cx + r + 1.0) as i32 {
            let d = (px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy);
            let cov = smoothstep(r + 0.7, r - 0.6, d) * alpha;
            if cov > 0.01 {
                c.blend(px, py, col, cov);
            }
        }
    }
}

fn draw_circle_outline_aa(c: &mut Canvas, cx: f32, cy: f32, r: f32, stroke: f32, col: [f32; 3], alpha: f32) {
    let half = stroke * 0.5;
    for py in (cy - r - half - 1.5) as i32..=(cy + r + half + 1.5) as i32 {
        for px in (cx - r - half - 1.5) as i32..=(cx + r + half + 1.5) as i32 {
            let d = ((px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy) - r).abs();
            let cov = smoothstep(half + 0.7, half - 0.5, d) * alpha;
            if cov > 0.01 {
                c.blend(px, py, col, cov);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_line_aa(c: &mut Canvas, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, col: [f32; 3], alpha: f32) {
    let min_x = x0.min(x1).floor() as i32 - 2;
    let max_x = x0.max(x1).ceil() as i32 + 2;
    let min_y = y0.min(y1).floor() as i32 - 2;
    let max_y = y0.max(y1).ceil() as i32 + 2;
    let vx = x1 - x0;
    let vy = y1 - y0;
    let len2 = (vx * vx + vy * vy).max(1e-5);
    let hw = width * 0.5;
    for py in min_y..=max_y {
        for px in min_x..=max_x {
            let fx = px as f32 + 0.5;
            let fy = py as f32 + 0.5;
            let t = (((fx - x0) * vx + (fy - y0) * vy) / len2).clamp(0.0, 1.0);
            let d = (fx - (x0 + t * vx)).hypot(fy - (y0 + t * vy));
            let cov = smoothstep(hw + 0.65, hw - 0.45, d) * alpha;
            if cov > 0.01 {
                c.blend(px, py, col, cov);
            }
        }
    }
}

#[inline]
fn sdf_round_rect(px: f32, py: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let r = r.min(hw).min(hh);
    let qx = px.abs() - (hw - r);
    let qy = py.abs() - (hh - r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

#[inline]
fn sdf_hex(px: f32, py: f32, r: f32) -> f32 {
    let ax = px.abs();
    let ay = py.abs();
    (ax * 0.866_025_4 + ay * 0.5).max(ay) - r
}

#[inline]
fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline]
fn hash2(x: i32, y: i32) -> f32 {
    let mut n = (x.wrapping_mul(374_761_393)).wrapping_add(y.wrapping_mul(668_265_263)) as u32;
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0xFFFF) as f32 / 65535.0
}

fn fmt_angle_signed(deg: f32) -> String {
    let d = if deg.abs() < 0.05 { 0.0 } else { deg.clamp(-99.9, 99.9) };
    if d < 0.0 {
        format!("-{:.1}°", d.abs())
    } else {
        format!("+{:.1}°", d)
    }
}

fn fmt_angle_signed_short(deg: f32) -> String {
    fmt_angle_signed(deg)
}

fn draw_text_embossed_centered(c: &mut Canvas, cx: i32, y: i32, text: &str, dark: [f32; 3], light: [f32; 3], scale: i32) {
    let tw = (text.chars().count() as i32 * 6 - 1) * scale;
    draw_text_embossed(c, cx - tw / 2, y, text, dark, light, scale);
}

fn draw_text_embossed(c: &mut Canvas, x: i32, y: i32, text: &str, dark: [f32; 3], light: [f32; 3], scale: i32) {
    draw_text_crisp(c, x, y + 1, text, light, scale);
    draw_text_crisp(c, x, y, text, dark, scale);
}

pub fn draw_text_crisp(c: &mut Canvas, x: i32, y: i32, text: &str, col: [f32; 3], scale: i32) {
    let mut cx = x;
    for ch in text.chars() {
        let g = glyph_5x7(ch.to_ascii_uppercase());
        for (row, &bits) in g.iter().enumerate() {
            for col_i in 0..5 {
                if (bits >> (4 - col_i)) & 1 != 0 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            c.blend(cx + col_i * scale + sx, y + row as i32 * scale + sy, col, 0.96);
                        }
                    }
                }
            }
        }
        cx += 6 * scale;
    }
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0E],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x0E, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x01, 0x0E],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '°' => [0x06, 0x09, 0x06, 0x00, 0x00, 0x00, 0x00],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '·' => [0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00],
        _ => [0x00; 7],
    }
}

/// Write an RGB888 canvas to a PNG file.
pub fn save_canvas_png(canvas: &Canvas, path: &std::path::Path) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let w = std::io::BufWriter::new(file);
    let mut enc = png::Encoder::new(w, canvas.w as u32, canvas.h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(&canvas.buf).map_err(|e| e.to_string())?;
    Ok(())
}

/// Export all 5 styles x 3 XYZ orientations = 15 live app screens onto a single crisp contact sheet PNG.
pub fn render_matrix_sheet(path: &std::path::Path) -> Result<(), String> {
    // 5 rows (WOOD, PLASTIC, BRASS, ALUMINUM, CARBON) x 3 columns (Z Flat 320x170, X Horiz 320x170, Y Vert 170x320 rotated or upright!)
    // Let's lay out 5 columns (1 per style) x 3 rows (Z Flat 320x170, X Horiz 320x170, Y Vert 170x320) -> 1740 x 790 crisp studio sheet!
    let col_w = 344usize;
    let margin = 24usize;
    let header_h = 54usize;
    let w = margin * 2 + STYLE_COUNT * col_w;
    let h = header_h + 196 + 196 + 356 + margin;
    let mut sheet = Canvas::new(w, h);
    fill_rect(&mut sheet, 0, 0, w as i32, h as i32, [24.0, 28.0, 34.0]);

    draw_text_crisp(&mut sheet, margin as i32, 16, "IMU · 5 MATERIALS X 3 XYZ ORIENTATIONS (ACTUAL 320X170 / 170X320 RENDERS)", [236.0, 240.0, 246.0], 2);

    let mut renderer = Renderer::new();
    for s in 0..STYLE_COUNT {
        let x0 = (margin + s * col_w) as i32;
        let title = format!("{}. {}", s + 1, style_name(s));
        draw_text_crisp(&mut sheet, x0 + 12, 44, &title, [238.0, 206.0, 108.0], 1);

        // Row 1: Z Flat 2D Bullseye (320x170)
        let mut st_flat = LevelState::new(OrientationSetting::Auto, ActiveLayout::Flat);
        st_flat.snap_for_preview(ActiveLayout::Flat, 0.1, -0.2);
        let c_flat = renderer.render(s, &st_flat, true, None).clone();
        draw_text_crisp(&mut sheet, x0 + 12, 60, "Z · FLAT 2D", [148.0, 160.0, 174.0], 1);
        sheet.blit_at(&c_flat, x0 + 12, 72);

        // Row 2: X Horizontal Bar (320x170)
        let mut st_horiz = LevelState::new(OrientationSetting::Auto, ActiveLayout::Horiz0);
        st_horiz.snap_for_preview(ActiveLayout::Horiz0, 0.0, -0.1);
        let c_horiz = renderer.render(s, &st_horiz, true, None).clone();
        draw_text_crisp(&mut sheet, x0 + 12, 256, "X · HORIZONTAL", [148.0, 160.0, 174.0], 1);
        sheet.blit_at(&c_horiz, x0 + 12, 268);

        // Row 3: Y Vertical Plumb (170x320 centered in column)
        let mut st_vert = LevelState::new(OrientationSetting::Auto, ActiveLayout::Vert90);
        st_vert.snap_for_preview(ActiveLayout::Vert90, -0.1, 0.2);
        let c_vert = renderer.render(s, &st_vert, true, None).clone();
        draw_text_crisp(&mut sheet, x0 + 87, 452, "Y · VERTICAL PLUMB", [148.0, 160.0, 174.0], 1);
        sheet.blit_at(&c_vert, x0 + 87, 464);
    }

    save_canvas_png(&sheet, path)
}

/// Render a high-resolution 256x256 skeuomorphic launcher icon for APPLaunch (`cp0-imu.png`).
pub fn render_app_icon(path: &std::path::Path) -> Result<(), String> {
    let mut hi = Canvas::new(512, 512);
    for py in 0..512 {
        let ny = py as f32 / 512.0;
        for px in 0..512 {
            let fx = px as f32 + 0.5 - 256.0;
            let fy = py as f32 + 0.5 - 256.0;
            let d = sdf_round_rect(fx, fy, 236.0, 236.0, 68.0);
            if d > 1.0 {
                hi.set_rgb(px, py, [14, 16, 18]);
                continue;
            }
            let grad = 1.08 - ny * 0.34;
            let brush = (hash2(px / 10, py) - 0.5) * 10.0;
            let mut r = 240.0 * grad + brush;
            let mut g = 186.0 * grad + brush * 0.8;
            let mut b = 18.0 * grad + brush * 0.2;
            let di = sdf_round_rect(fx, fy, 204.0, 204.0, 48.0);
            if di < 0.0 {
                let k = smoothstep(0.0, -6.0, di);
                let g2 = 1.06 - ny * 0.30;
                let bg2 = [40.0 * g2 + brush * 0.5, 43.0 * g2 + brush * 0.5, 48.0 * g2 + brush * 0.5];
                r = r * (1.0 - k) + bg2[0] * k;
                g = g * (1.0 - k) + bg2[1] * k;
                b = b * (1.0 - k) + bg2[2] * k;
            }
            hi.set_rgb(px, py, [r.clamp(0.0, 255.0) as u8, g.clamp(0.0, 255.0) as u8, b.clamp(0.0, 255.0) as u8]);
        }
    }
    draw_chamfer_frame(&mut hi, 20.0, 20.0, 472.0, 472.0, 68.0, [255.0, 236.0, 128.0], [96.0, 68.0, 6.0], 8.0, true);
    for &(sx, sy) in &[(88.0, 88.0), (424.0, 88.0), (88.0, 424.0), (424.0, 424.0)] {
        draw_hex_screw(&mut hi, sx, sy, 18.0);
    }
    draw_knurled_ring(&mut hi, 256.0, 236.0, 162.0, 134.0, 96, [202.0, 174.0, 108.0]);
    let pal = palette_for_style(1); // High-visibility neon green bullseye
    draw_bullseye(&mut hi, 256.0, 236.0, 132.0, 0.14, -0.10, Some([0.38, -0.44]), &pal);

    draw_round_box(&mut hi, 152.0, 404.0, 208.0, 56.0, 14.0, [24.0, 26.0, 30.0], [218.0, 186.0, 96.0], 0.96);
    let col = [244.0, 248.0, 252.0];
    let sw = 7.6;
    draw_line_aa(&mut hi, 204.0, 417.0, 204.0, 447.0, sw, col, 1.0);
    draw_line_aa(&mut hi, 195.0, 417.0, 213.0, 417.0, sw * 0.78, col, 1.0);
    draw_line_aa(&mut hi, 195.0, 447.0, 213.0, 447.0, sw * 0.78, col, 1.0);
    draw_line_aa(&mut hi, 232.0, 447.0, 232.0, 417.0, sw, col, 1.0);
    draw_line_aa(&mut hi, 232.0, 417.0, 253.0, 439.0, sw * 0.92, col, 1.0);
    draw_line_aa(&mut hi, 253.0, 439.0, 274.0, 417.0, sw * 0.92, col, 1.0);
    draw_line_aa(&mut hi, 274.0, 417.0, 274.0, 447.0, sw, col, 1.0);
    draw_line_aa(&mut hi, 294.0, 417.0, 294.0, 438.0, sw, col, 1.0);
    draw_line_aa(&mut hi, 322.0, 417.0, 322.0, 438.0, sw, col, 1.0);
    for seg in 0..16 {
        let a0 = seg as f32 / 16.0 * PI;
        let a1 = (seg + 1) as f32 / 16.0 * PI;
        draw_line_aa(
            &mut hi,
            308.0 + a0.cos() * 14.0,
            437.0 + a0.sin() * 10.5,
            308.0 + a1.cos() * 14.0,
            437.0 + a1.sin() * 10.5,
            sw,
            col,
            1.0,
        );
    }

    let icon = hi.downsample_2x();
    save_canvas_png(&icon, path)
}
