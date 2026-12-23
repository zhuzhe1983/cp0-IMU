//! CardputerZero BMI270 Linux IIO accelerometer driver, 4-way + flat auto-orientation
//! state machine with Schmitt hysteresis, calibration persistence, and fluid bubble physics.

use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const DEFAULT_BMI270_SCALE: f32 = 0.00059855; // +/-2g: 9.80665 / 16384
const G_MPS2: f32 = 9.80665;

/// User-selectable orientation behavior (`5 Auto` key cycles these).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrientationSetting {
    Auto,
    Flat,
    Horiz,
    Vert,
}

impl OrientationSetting {
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Flat,
            Self::Flat => Self::Horiz,
            Self::Horiz => Self::Vert,
            Self::Vert => Self::Auto,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "AUTO",
            Self::Flat => "FLAT",
            Self::Horiz => "HORIZ",
            Self::Vert => "VERT",
        }
    }

    pub fn to_id(self) -> u8 {
        match self {
            Self::Auto => 0,
            Self::Flat => 1,
            Self::Horiz => 2,
            Self::Vert => 3,
        }
    }

    pub fn from_id(id: u8) -> Self {
        match id {
            1 => Self::Flat,
            2 => Self::Horiz,
            3 => Self::Vert,
            _ => Self::Auto,
        }
    }
}

/// Active physical layout + screen rotation on the 320x170 LCD.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActiveLayout {
    /// Device lying roughly flat -> 320x170 landscape 2D circular bullseye.
    Flat,
    /// Upright horizontal bar, right-side-up (0 deg rotation).
    Horiz0,
    /// Upright horizontal bar, upside-down (180 deg rotation for ceilings/under-shelves).
    Horiz180,
    /// Upright vertical plumb, right edge pointing up (90 deg CW portrait 170x320).
    Vert90,
    /// Upright vertical plumb, left edge pointing up (270 deg CW portrait 170x320).
    Vert270,
}

impl ActiveLayout {
    pub fn is_portrait(self) -> bool {
        matches!(self, Self::Vert90 | Self::Vert270)
    }

    pub fn is_flat(self) -> bool {
        matches!(self, Self::Flat)
    }

    pub fn is_horiz(self) -> bool {
        matches!(self, Self::Horiz0 | Self::Horiz180)
    }

    pub fn mode_tag(self) -> &'static str {
        match self {
            Self::Flat => "FLAT",
            Self::Horiz0 | Self::Horiz180 => "HORIZ",
            Self::Vert90 | Self::Vert270 => "PLUMB",
        }
    }
}

/// Logical canvas dimensions for a layout.
pub fn canvas_dims(layout: ActiveLayout) -> (usize, usize) {
    if layout.is_portrait() {
        (170, 320)
    } else {
        (320, 170)
    }
}

/// Live BMI270 reader backed by pre-opened Linux IIO sysfs file descriptors.
pub struct ImuSensor {
    fds: Option<[File; 3]>,
    scale: f32,
    /// Adaptive low-pass filtered acceleration in screen coordinates (m/s^2):
    /// +ax = screen right pointing up, +ay = screen top pointing up, +az = screen face pointing up.
    smooth: Option<[f32; 3]>,
    /// Persistent factory/user calibration bias in m/s^2 (small flat-surface trim).
    cal_bias: [f32; 3],
    /// Simulation fallback state when running off-device (e.g. macOS or --sim).
    sim_mode: bool,
    sim_fixed: Option<(f32, f32)>,
    sim_start: Instant,
}

impl ImuSensor {
    pub fn open(sim_fixed: Option<(f32, f32)>, force_sim: bool) -> Self {
        let mut sensor = Self {
            fds: None,
            scale: DEFAULT_BMI270_SCALE,
            smooth: None,
            cal_bias: [0.0; 3],
            sim_mode: force_sim || sim_fixed.is_some(),
            sim_fixed,
            sim_start: Instant::now(),
        };
        if !sensor.sim_mode {
            if let Some((fds, scale)) = discover_bmi270() {
                sensor.fds = Some(fds);
                sensor.scale = scale;
            } else {
                sensor.sim_mode = true;
            }
        }
        sensor
    }

    pub fn is_hardware(&self) -> bool {
        self.fds.is_some()
    }

    pub fn cal_bias(&self) -> [f32; 3] {
        self.cal_bias
    }

    pub fn set_cal_bias(&mut self, bias: [f32; 3]) {
        self.cal_bias = bias;
    }

    /// Calibrate flat/current true-level gravity bias assuming device is resting on a true
    /// level surface in its dominant axis.
    pub fn calibrate_level_here(&mut self) -> bool {
        let Some([ax, ay, az]) = self.smooth else {
            return false;
        };
        // Remove previous bias first to compute raw gravity vector.
        let rx = ax + self.cal_bias[0];
        let ry = ay + self.cal_bias[1];
        let rz = az + self.cal_bias[2];
        let g = (rx * rx + ry * ry + rz * rz).sqrt().max(0.1);
        // Snap dominant axis to +/-g and treat residual transverse components as bias.
        let (ax_abs, ay_abs, az_abs) = (rx.abs(), ry.abs(), rz.abs());
        let new_bias = if az_abs >= ax_abs && az_abs >= ay_abs {
            [rx, ry, 0.0]
        } else if ay_abs >= ax_abs {
            [rx, 0.0, rz]
        } else {
            [0.0, ry, rz]
        };
        // Guard against calibrating on a steep slope (> 8 deg).
        if new_bias[0].abs() < g * 0.14
            && new_bias[1].abs() < g * 0.14
            && new_bias[2].abs() < g * 0.14
        {
            self.cal_bias = new_bias;
            return true;
        }
        false
    }

    #[allow(dead_code)]
    pub fn clear_calibration(&mut self) {
        self.cal_bias = [0.0; 3];
    }

    /// Read filtered screen-frame acceleration `(ax, ay, az)` in m/s^2.
    pub fn read_accel(&mut self) -> [f32; 3] {
        let raw = if let Some(fds) = self.fds.as_mut() {
            let sx = read_iio_raw(&mut fds[0]).unwrap_or(0) as f32 * self.scale;
            let sy = read_iio_raw(&mut fds[1]).unwrap_or(0) as f32 * self.scale;
            let sz = read_iio_raw(&mut fds[2]).unwrap_or(0) as f32 * self.scale;
            // Official CardputerZero BMI270 -> screen coordinate mapping:
            // +ax = screen right up, +ay = screen top up, +az = screen face up.
            [
                sy - self.cal_bias[0],
                -sx - self.cal_bias[1],
                sz - self.cal_bias[2],
            ]
        } else if let Some((roll_deg, pitch_deg)) = self.sim_fixed {
            let r = roll_deg.to_radians();
            let p = pitch_deg.to_radians();
            [G_MPS2 * r.sin(), G_MPS2 * p.sin(), G_MPS2 * (r.cos() * p.cos())]
        } else {
            // Smooth gentle demo motion when no BMI270 hardware is attached.
            let t = self.sim_start.elapsed().as_secs_f32();
            let roll = (t * 0.85).sin() * 4.5_f32.to_radians();
            let pitch = (t * 0.62).cos() * 3.2_f32.to_radians();
            [G_MPS2 * roll.sin(), G_MPS2 * pitch.sin(), G_MPS2 * (roll.cos() * pitch.cos())]
        };

        let smoothed = match self.smooth {
            None => raw,
            Some(prev) => {
                // Adaptive low-pass: calm & jitter-free when nearly still, snappy when tilted fast.
                let diff = ((raw[0] - prev[0]).powi(2)
                    + (raw[1] - prev[1]).powi(2)
                    + (raw[2] - prev[2]).powi(2))
                .sqrt();
                let alpha = (0.14 + (diff / 1.4).min(0.45)).clamp(0.14, 0.58);
                [
                    prev[0] + alpha * (raw[0] - prev[0]),
                    prev[1] + alpha * (raw[1] - prev[1]),
                    prev[2] + alpha * (raw[2] - prev[2]),
                ]
            }
        };
        self.smooth = Some(smoothed);
        smoothed
    }
}

fn discover_bmi270() -> Option<([File; 3], f32)> {
    let entries = fs::read_dir("/sys/bus/iio/devices").ok()?;
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("iio:device"))
        })
        .collect();
    dirs.sort();
    for dir in dirs {
        let name = fs::read_to_string(dir.join("name"))
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if !(name.contains("bmi270") || name.contains("bmi260") || name.contains("accel")) {
            continue;
        }
        let fx = File::open(dir.join("in_accel_x_raw")).ok();
        let fy = File::open(dir.join("in_accel_y_raw")).ok();
        let fz = File::open(dir.join("in_accel_z_raw")).ok();
        if let (Some(fx), Some(fy), Some(fz)) = (fx, fy, fz) {
            let scale = fs::read_to_string(dir.join("in_accel_scale"))
                .ok()
                .and_then(|s| s.trim().parse::<f32>().ok())
                .filter(|&v| v.is_finite() && v > 0.0)
                .unwrap_or(DEFAULT_BMI270_SCALE);
            return Some(([fx, fy, fz], scale));
        }
    }
    None
}

fn read_iio_raw(file: &mut File) -> Option<i32> {
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut buf = [0u8; 32];
    let n = file.read(&mut buf).ok()?;
    let s = std::str::from_utf8(&buf[..n]).ok()?;
    s.trim().parse::<i32>().ok()
}

/// Complete physical spirit-level state for rendering and sound triggers.
#[derive(Clone, Debug)]
pub struct LevelState {
    pub layout: ActiveLayout,
    pub setting: OrientationSetting,
    /// Primary display angle in degrees (Horiz roll, Vert plumb lean, or Flat X).
    pub primary_deg: f32,
    /// Secondary angle in degrees (Flat Y / Horiz front-back pitch / Vert wall pitch).
    pub secondary_deg: f32,
    /// 1D primary bubble position normalized to [-1.0, 1.0].
    pub bubble_1d: f32,
    pub bubble_1d_vel: f32,
    /// 2D bullseye bubble position normalized within unit circle (x, y).
    pub bubble_2d: [f32; 2],
    pub bubble_2d_vel: [f32; 2],
    /// Tiny secondary micro-bubble floating in the 2D bullseye dome for extra realism.
    pub micro_2d: [f32; 2],
    /// True when within level deadband (`<= 0.35 deg` 1D / `<= 0.45 deg` 2D).
    pub is_level: bool,
    /// Relative zero active (`6 Zero`).
    pub zero_active: bool,
    /// Reading frozen (`7 Hold`).
    pub held: bool,
    /// Gravity magnitude in g.
    pub g_mag: f32,
    /// Pending orientation candidate for smooth dwell hysteresis.
    pending_layout: Option<(ActiveLayout, Instant)>,
    /// Relative zero offsets `(primary_zero, secondary_zero)`.
    zero_offsets: (f32, f32),
    /// Last raw un-zeroed angles for instant `set_zero`.
    last_raw: (f32, f32),
}

impl LevelState {
    pub fn new(setting: OrientationSetting, initial_layout: ActiveLayout) -> Self {
        Self {
            layout: initial_layout,
            setting,
            primary_deg: 0.0,
            secondary_deg: 0.0,
            bubble_1d: 0.0,
            bubble_1d_vel: 0.0,
            bubble_2d: [0.0, 0.0],
            bubble_2d_vel: [0.0, 0.0],
            micro_2d: [0.22, -0.18],
            is_level: true,
            zero_active: false,
            held: false,
            g_mag: 1.0,
            pending_layout: None,
            zero_offsets: (0.0, 0.0),
            last_raw: (0.0, 0.0),
        }
    }

    pub fn set_setting(&mut self, setting: OrientationSetting) {
        self.setting = setting;
        self.pending_layout = None;
        match setting {
            OrientationSetting::Flat => self.layout = ActiveLayout::Flat,
            OrientationSetting::Horiz => {
                if !self.layout.is_horiz() {
                    self.layout = ActiveLayout::Horiz0;
                }
            }
            OrientationSetting::Vert => {
                if !self.layout.is_portrait() {
                    self.layout = ActiveLayout::Vert90;
                }
            }
            OrientationSetting::Auto => {}
        }
    }

    pub fn toggle_zero(&mut self) -> bool {
        if self.zero_active {
            self.zero_active = false;
            self.zero_offsets = (0.0, 0.0);
        } else {
            self.zero_active = true;
            self.zero_offsets = self.last_raw;
        }
        self.zero_active
    }

    pub fn clear_zero(&mut self) {
        self.zero_active = false;
        self.zero_offsets = (0.0, 0.0);
    }

    pub fn toggle_hold(&mut self) -> bool {
        self.held = !self.held;
        self.held
    }

    /// Snap bubble directly to angle (for static `--preview` renders).
    pub fn snap_for_preview(&mut self, layout: ActiveLayout, primary_deg: f32, secondary_deg: f32) {
        self.layout = layout;
        self.primary_deg = primary_deg;
        self.secondary_deg = secondary_deg;
        self.bubble_1d = nonlinear_bubble_pos(primary_deg, 14.0);
        self.bubble_1d_vel = 0.0;
        let bx = nonlinear_bubble_pos(primary_deg, 16.0);
        let by = nonlinear_bubble_pos(-secondary_deg, 16.0);
        let r = (bx * bx + by * by).sqrt();
        if r > 0.88 {
            self.bubble_2d = [bx / r * 0.88, by / r * 0.88];
        } else {
            self.bubble_2d = [bx, by];
        }
        self.micro_2d = [
            (self.bubble_2d[0] + 0.34).clamp(-0.78, 0.78),
            (self.bubble_2d[1] - 0.38).clamp(-0.78, 0.78),
        ];
        self.is_level = if layout.is_flat() {
            primary_deg.hypot(secondary_deg) <= 0.45
        } else {
            primary_deg.abs() <= 0.35
        };
    }

    /// Advance orientation detection and real fluid-damped bubble physics.
    /// Returns `true` if `layout` switched on this frame.
    pub fn update(&mut self, accel: [f32; 3], dt: f32) -> bool {
        let [ax, ay, az] = accel;
        let g = (ax * ax + ay * ay + az * az).sqrt().max(0.1);
        self.g_mag = g / G_MPS2;

        // 1. Auto-orientation detection with Schmitt-trigger hysteresis + 260ms dwell.
        let mut layout_changed = false;
        let desired = self.detect_desired_layout(ax, ay, az, g);
        if desired != self.layout {
            let now = Instant::now();
            match self.pending_layout {
                Some((cand, since)) if cand == desired => {
                    if now.duration_since(since) >= Duration::from_millis(260) {
                        self.layout = desired;
                        self.pending_layout = None;
                        self.zero_active = false;
                        self.zero_offsets = (0.0, 0.0);
                        layout_changed = true;
                    }
                }
                _ => {
                    self.pending_layout = Some((desired, now));
                }
            }
        } else {
            self.pending_layout = None;
        }

        if self.held {
            return layout_changed;
        }

        // 2. Compute layout-specific physical tilt angles.
        // In every orientation, positive primary_deg moves the bubble right/up toward the higher side.
        let (raw_primary, raw_secondary) = match self.layout {
            ActiveLayout::Flat => {
                let roll = ax.atan2(ay.hypot(az)).to_degrees();
                let pitch = ay.atan2(ax.hypot(az)).to_degrees();
                (roll, pitch)
            }
            ActiveLayout::Horiz0 => {
                // Upright landscape: +ax = right side higher -> bubble floats right (+).
                let roll = ax.atan2(ay.abs().max(0.05)).to_degrees();
                let pitch = az.atan2(ay.hypot(ax)).to_degrees();
                (roll, pitch)
            }
            ActiveLayout::Horiz180 => {
                // Upside-down landscape (180-deg flipped canvas): -ax is visual right higher!
                let roll = (-ax).atan2(ay.abs().max(0.05)).to_degrees();
                let pitch = az.atan2(ay.hypot(ax)).to_degrees();
                (roll, pitch)
            }
            ActiveLayout::Vert90 => {
                // Right edge up (portrait canvas 170x320 rotated 90 CW):
                // Physical screen-bottom (-ay) is now visual portrait RIGHT -> -ay higher moves right.
                let plumb = (-ay).atan2(ax.abs().max(0.05)).to_degrees();
                let lean = az.atan2(ax.hypot(ay)).to_degrees();
                (plumb, lean)
            }
            ActiveLayout::Vert270 => {
                // Left edge up (portrait canvas 170x320 rotated 90 CCW):
                // Physical screen-top (+ay) is now visual portrait RIGHT -> +ay higher moves right.
                let plumb = ay.atan2(ax.abs().max(0.05)).to_degrees();
                let lean = az.atan2(ax.hypot(ay)).to_degrees();
                (plumb, lean)
            }
        };

        self.last_raw = (raw_primary, raw_secondary);
        self.primary_deg = raw_primary - self.zero_offsets.0;
        self.secondary_deg = raw_secondary - self.zero_offsets.1;

        self.is_level = if self.layout.is_flat() {
            self.primary_deg.hypot(self.secondary_deg) <= 0.45
        } else {
            self.primary_deg.abs() <= 0.35
        };

        // 3. Real damped fluid-bubble spring physics (alcohol viscosity feel).
        let dt = dt.clamp(0.004, 0.05);
        let omega = 13.5_f32; // Natural frequency (rad/s)
        let zeta = 0.74_f32; // Slightly underdamped for organic liquid settle

        let target_1d = nonlinear_bubble_pos(self.primary_deg, 14.0);
        let acc_1d = omega * omega * (target_1d - self.bubble_1d) - 2.0 * zeta * omega * self.bubble_1d_vel;
        self.bubble_1d_vel += acc_1d * dt;
        self.bubble_1d += self.bubble_1d_vel * dt;
        if self.bubble_1d > 1.0 {
            self.bubble_1d = 1.0;
            self.bubble_1d_vel *= -0.18;
        } else if self.bubble_1d < -1.0 {
            self.bubble_1d = -1.0;
            self.bubble_1d_vel *= -0.18;
        }

        // 2D bullseye bubble physics
        let mut tx = nonlinear_bubble_pos(self.primary_deg, 16.0);
        let mut ty = nonlinear_bubble_pos(-self.secondary_deg, 16.0);
        let tr = tx.hypot(ty);
        if tr > 0.88 {
            tx = tx / tr * 0.88;
            ty = ty / tr * 0.88;
        }
        for i in 0..2 {
            let tgt = if i == 0 { tx } else { ty };
            let a = omega * omega * (tgt - self.bubble_2d[i]) - 2.0 * zeta * omega * self.bubble_2d_vel[i];
            self.bubble_2d_vel[i] += a * dt;
            self.bubble_2d[i] += self.bubble_2d_vel[i] * dt;
        }
        let r2 = self.bubble_2d[0].hypot(self.bubble_2d[1]);
        if r2 > 0.88 {
            self.bubble_2d[0] = self.bubble_2d[0] / r2 * 0.88;
            self.bubble_2d[1] = self.bubble_2d[1] / r2 * 0.88;
            self.bubble_2d_vel[0] *= -0.15;
            self.bubble_2d_vel[1] *= -0.15;
        }

        // Tiny secondary micro-bubble drifts smoothly near the upper-right of the dome
        let mx_tgt = (tx * 0.82 + 0.34).clamp(-0.82, 0.82);
        let my_tgt = (ty * 0.82 - 0.36).clamp(-0.82, 0.82);
        let mr = mx_tgt.hypot(my_tgt);
        let (mx_tgt, my_tgt) = if mr > 0.84 {
            (mx_tgt / mr * 0.84, my_tgt / mr * 0.84)
        } else {
            (mx_tgt, my_tgt)
        };
        self.micro_2d[0] += (mx_tgt - self.micro_2d[0]) * (dt * 4.2);
        self.micro_2d[1] += (my_tgt - self.micro_2d[1]) * (dt * 4.2);

        layout_changed
    }

    fn detect_desired_layout(&self, ax: f32, ay: f32, az: f32, g: f32) -> ActiveLayout {
        let nx = ax / g;
        let ny = ay / g;
        let nz = az / g;

        match self.setting {
            OrientationSetting::Flat => ActiveLayout::Flat,
            OrientationSetting::Horiz => {
                if self.layout == ActiveLayout::Horiz180 {
                    if ny > 0.30 {
                        ActiveLayout::Horiz0
                    } else {
                        ActiveLayout::Horiz180
                    }
                } else if ny < -0.35 {
                    ActiveLayout::Horiz180
                } else {
                    ActiveLayout::Horiz0
                }
            }
            OrientationSetting::Vert => {
                if self.layout == ActiveLayout::Vert270 {
                    if nx > 0.30 {
                        ActiveLayout::Vert90
                    } else {
                        ActiveLayout::Vert270
                    }
                } else if nx < -0.30 {
                    ActiveLayout::Vert270
                } else {
                    ActiveLayout::Vert90
                }
            }
            OrientationSetting::Auto => {
                // Schmitt hysteresis between Flat (2D bullseye) and Upright (Horiz/Vert).
                let flat_thresh = if self.layout.is_flat() { 0.56 } else { 0.72 };
                if nz.abs() > flat_thresh {
                    return ActiveLayout::Flat;
                }
                // Upright: decide between Horiz (long edge horizontal) and Vert (short edge vertical).
                let vert_ratio = if self.layout.is_portrait() { 0.80 } else { 1.25 };
                if nx.abs() > ny.abs() * vert_ratio {
                    if self.layout == ActiveLayout::Vert270 && nx < 0.25 {
                        ActiveLayout::Vert270
                    } else if self.layout == ActiveLayout::Vert90 && nx > -0.25 {
                        ActiveLayout::Vert90
                    } else if nx >= 0.0 {
                        ActiveLayout::Vert90
                    } else {
                        ActiveLayout::Vert270
                    }
                } else if self.layout == ActiveLayout::Horiz180 && ny < 0.25 {
                    ActiveLayout::Horiz180
                } else if self.layout == ActiveLayout::Horiz0 && ny > -0.35 {
                    ActiveLayout::Horiz0
                } else if ny >= 0.0 {
                    ActiveLayout::Horiz0
                } else {
                    ActiveLayout::Horiz180
                }
            }
        }
    }
}

/// Slightly nonlinear high-precision sensitivity curve: extra sensitive within +/-3 deg
/// like a barrel-ground Stabila glass vial, while still smoothly reading up to +/-range.
fn nonlinear_bubble_pos(deg: f32, full_scale_deg: f32) -> f32 {
    let sign = deg.signum();
    let mag = (deg.abs() / full_scale_deg).min(1.0);
    // Blend 65% linear + 35% sqrt-like boost near zero for fine centering feel
    let shaped = 0.65 * mag + 0.35 * mag.powf(0.72);
    (sign * shaped).clamp(-1.0, 1.0)
}

/// Persistent user config saved to `~/.config/cp0-imu/settings.ini`.
#[derive(Clone, Debug)]
pub struct SavedConfig {
    pub style: usize,
    pub orientation: OrientationSetting,
    pub sound: bool,
    pub cal_bias: [f32; 3],
}

impl Default for SavedConfig {
    fn default() -> Self {
        Self {
            style: 0,
            orientation: OrientationSetting::Auto,
            sound: true,
            cal_bias: [0.0; 3],
        }
    }
}

fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("cp0-imu").join("settings.ini"))
}

impl SavedConfig {
    pub fn load() -> Self {
        let mut cfg = Self::default();
        let Some(path) = config_path() else {
            return cfg;
        };
        let Ok(text) = fs::read_to_string(path) else {
            return cfg;
        };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            match k {
                "style" => {
                    if let Ok(n) = v.parse::<usize>() {
                        cfg.style = n % crate::render::STYLE_COUNT;
                    }
                }
                "orientation" => {
                    if let Ok(n) = v.parse::<u8>() {
                        cfg.orientation = OrientationSetting::from_id(n);
                    }
                }
                "sound" => cfg.sound = v == "1" || v.eq_ignore_ascii_case("true"),
                "cal_x" => {
                    if let Ok(f) = v.parse::<f32>()
                        && f.is_finite()
                    {
                        cfg.cal_bias[0] = f;
                    }
                }
                "cal_y" => {
                    if let Ok(f) = v.parse::<f32>()
                        && f.is_finite()
                    {
                        cfg.cal_bias[1] = f;
                    }
                }
                "cal_z" => {
                    if let Ok(f) = v.parse::<f32>()
                        && f.is_finite()
                    {
                        cfg.cal_bias[2] = f;
                    }
                }
                _ => {}
            }
        }
        cfg
    }

    pub fn save(&self) {
        let Some(path) = config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let body = format!(
            "style={}\norientation={}\nsound={}\ncal_x={:.6}\ncal_y={:.6}\ncal_z={:.6}\n",
            self.style % crate::render::STYLE_COUNT,
            self.orientation.to_id(),
            if self.sound { 1 } else { 0 },
            self.cal_bias[0],
            self.cal_bias[1],
            self.cal_bias[2],
        );
        let _ = write_atomic(&path, &body);
    }
}

fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, content)?;
    fs::rename(tmp, path)
}
