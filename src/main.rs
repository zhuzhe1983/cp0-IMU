//! `cp0-imu` ("IMU") — Hyper-realistic skeuomorphic spirit level for M5Stack CardputerZero.
//!
//! Features:
//! - 4 tactile physical styles (`4` / `Z` / `C` / `Left` / `Right`): Carpenter, Brass, Titanium, Amber
//! - Smart 4-way + flat auto-orientation (`5` / `Tab`): Flat 2D Bullseye, Horizontal 0/180, Vertical Plumb 90/270
//! - Relative Zero (`6` short / `R`) + Persistent Level Calibration (`6` hold 1.1s / `K`)
//! - Reading Freeze (`7` / `Enter` / `Space`)
//! - Smart zero-clipping ES8389 level acoustics (`8` / `M`): crystal chime on level lock,
//!   motion-gated rising proximity ticks near 0 deg, tactile micro-switch detents.

mod fb;
mod imu;
mod input;
mod render;
mod sound;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use fb::Framebuffer;
use imu::{ActiveLayout, ImuSensor, LevelState, OrientationSetting, SavedConfig};
use input::{InputReader, UserAction};
use render::{Renderer, STYLE_COUNT, render_app_icon, render_matrix_sheet, save_canvas_png, style_name};
use sound::{SoundCue, SoundEngine};

struct CliArgs {
    preview: Option<PathBuf>,
    render_icon: Option<PathBuf>,
    render_matrix: Option<PathBuf>,
    style: Option<usize>,
    mode: Option<String>,
    roll: f32,
    pitch: f32,
    sim: bool,
    hold: bool,
    zero: bool,
}

fn parse_args() -> CliArgs {
    let mut out = CliArgs {
        preview: None,
        render_icon: None,
        render_matrix: None,
        style: None,
        mode: None,
        roll: 0.0,
        pitch: 0.0,
        sim: false,
        hold: false,
        zero: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--preview" => out.preview = it.next().map(PathBuf::from),
            "--render-icon" => out.render_icon = it.next().map(PathBuf::from),
            "--render-matrix" => out.render_matrix = it.next().map(PathBuf::from),
            "--style" => out.style = it.next().and_then(|s| s.parse().ok()),
            "--mode" => out.mode = it.next(),
            "--roll" => {
                if let Some(v) = it.next().and_then(|s| s.parse().ok()) {
                    out.roll = v;
                }
            }
            "--pitch" => {
                if let Some(v) = it.next().and_then(|s| s.parse().ok()) {
                    out.pitch = v;
                }
            }
            "--sim" => out.sim = true,
            "--hold" => out.hold = true,
            "--zero" => out.zero = true,
            "-h" | "--help" => {
                println!(
                    "cp0-imu (IMU Spirit Level for CardputerZero)\n\
                     Options:\n\
                       --preview <out.png>    Render a single preview frame to PNG and exit\n\
                       --render-icon <out.png> Render the 256x256 APPLaunch icon PNG and exit\n\
                       --render-matrix <out.png> Render the 5x3 style/orientation overview PNG\n\
                       --style <0..4>         0=Wood 1=Plastic 2=Brass 3=Aluminum 4=Carbon\n\
                       --mode <flat|horiz|vert> Layout mode for preview/start\n\
                       --roll <deg>           Preview/sim roll or plumb angle\n\
                       --pitch <deg>          Preview/sim pitch or lean angle\n\
                       --sim                  Run simulated motion without BMI270 hardware"
                );
                std::process::exit(0);
            }
            _ => {}
        }
    }
    out
}

fn layout_from_mode(mode: &str) -> (OrientationSetting, ActiveLayout) {
    match mode.to_ascii_lowercase().as_str() {
        "flat" => (OrientationSetting::Flat, ActiveLayout::Flat),
        "vert" | "vertical" | "plumb" => (OrientationSetting::Vert, ActiveLayout::Vert90),
        "horiz" | "horizontal" => (OrientationSetting::Horiz, ActiveLayout::Horiz0),
        _ => (OrientationSetting::Auto, ActiveLayout::Horiz0),
    }
}

fn main() {
    let args = parse_args();

    if let Some(icon_path) = &args.render_icon {
        if let Err(e) = render_app_icon(icon_path) {
            eprintln!("render-icon failed: {e}");
            std::process::exit(1);
        }
        return;
    }

    if let Some(matrix_path) = &args.render_matrix {
        if let Err(e) = render_matrix_sheet(matrix_path) {
            eprintln!("render-matrix failed: {e}");
            std::process::exit(1);
        }
        return;
    }

    if let Some(preview_path) = &args.preview {
        let style = args.style.unwrap_or(0) % STYLE_COUNT;
        let (setting, layout) = args
            .mode
            .as_deref()
            .map(layout_from_mode)
            .unwrap_or((OrientationSetting::Auto, ActiveLayout::Horiz0));
        let mut state = LevelState::new(setting, layout);
        state.held = args.hold;
        state.zero_active = args.zero;
        state.snap_for_preview(layout, args.roll, args.pitch);

        let mut renderer = Renderer::new();
        let canvas = renderer.render(style, &state, true, None);
        if let Err(e) = save_canvas_png(canvas, preview_path) {
            eprintln!("preview export failed: {e}");
            std::process::exit(1);
        }
        return;
    }

    let running = Arc::new(AtomicBool::new(true));
    install_signal_handlers(Arc::clone(&running));

    let mut cfg = SavedConfig::load();
    if let Some(s) = args.style {
        cfg.style = s % STYLE_COUNT;
    }
    if let Some(m) = args.mode.as_deref() {
        cfg.orientation = layout_from_mode(m).0;
    }

    let mut sensor = ImuSensor::open(None, args.sim);
    sensor.set_cal_bias(cfg.cal_bias);

    let initial_layout = match cfg.orientation {
        OrientationSetting::Flat => ActiveLayout::Flat,
        OrientationSetting::Vert => ActiveLayout::Vert90,
        _ => ActiveLayout::Horiz0,
    };
    let mut state = LevelState::new(cfg.orientation, initial_layout);
    let mut input = InputReader::open();
    let mut sound = SoundEngine::start(cfg.sound);
    let mut renderer = Renderer::new();
    let mut fb = Framebuffer::open();

    // Prime initial sensor sample so first displayed frame already matches device gravity
    let first_accel = sensor.read_accel();
    for _ in 0..3 {
        state.update(first_accel, 1.0 / 60.0);
    }

    let mut toast: Option<(String, Instant)> = Some((
        format!(
            "{} · {}",
            style_name(cfg.style),
            if sensor.is_hardware() { "BMI270" } else { "DEMO" }
        ),
        Instant::now() + Duration::from_millis(1600),
    ));

    let frame_period = Duration::from_micros(16_667); // 60 Hz target
    let mut last_frame = Instant::now();

    while running.load(Ordering::Relaxed) {
        let loop_start = Instant::now();
        let dt = loop_start.duration_since(last_frame).as_secs_f32().clamp(0.004, 0.05);
        last_frame = loop_start;

        for act in input.poll() {
            match act {
                UserAction::NextStyle => {
                    cfg.style = (cfg.style + 1) % STYLE_COUNT;
                    cfg.save();
                    sound.play(SoundCue::KeyClick);
                    toast = Some((style_name(cfg.style).to_string(), Instant::now() + Duration::from_millis(1500)));
                }
                UserAction::PrevStyle => {
                    cfg.style = (cfg.style + STYLE_COUNT - 1) % STYLE_COUNT;
                    cfg.save();
                    sound.play(SoundCue::KeyClick);
                    toast = Some((style_name(cfg.style).to_string(), Instant::now() + Duration::from_millis(1500)));
                }
                UserAction::CycleOrientation => {
                    cfg.orientation = cfg.orientation.next();
                    state.set_setting(cfg.orientation);
                    cfg.save();
                    sound.play(SoundCue::ModeSwitch);
                    toast = Some((
                        format!("MODE: {}", cfg.orientation.label()),
                        Instant::now() + Duration::from_millis(1500),
                    ));
                }
                UserAction::ToggleZero => {
                    let on = state.toggle_zero();
                    sound.play(if on { SoundCue::ConfirmUp } else { SoundCue::ConfirmDown });
                    toast = Some((
                        if on { "ZERO SET" } else { "ZERO CLEARED" }.to_string(),
                        Instant::now() + Duration::from_millis(1400),
                    ));
                }
                UserAction::CalibrateHere => {
                    if sensor.calibrate_level_here() {
                        state.clear_zero();
                        cfg.cal_bias = sensor.cal_bias();
                        cfg.save();
                        sound.play(SoundCue::Calibrated);
                        toast = Some(("CALIBRATED 0.0°".to_string(), Instant::now() + Duration::from_millis(1900)));
                    } else {
                        sound.play(SoundCue::ConfirmDown);
                        toast = Some(("HOLD LEVEL TO CAL".to_string(), Instant::now() + Duration::from_millis(1800)));
                    }
                }
                UserAction::ToggleHold => {
                    let on = state.toggle_hold();
                    sound.play(if on { SoundCue::ConfirmUp } else { SoundCue::ConfirmDown });
                    toast = Some((
                        if on { "READING HELD" } else { "LIVE" }.to_string(),
                        Instant::now() + Duration::from_millis(1300),
                    ));
                }
                UserAction::ToggleSound => {
                    cfg.sound = !cfg.sound;
                    sound.set_enabled(cfg.sound);
                    cfg.save();
                    toast = Some((
                        if cfg.sound { "SOUND ON" } else { "SOUND MUTED" }.to_string(),
                        Instant::now() + Duration::from_millis(1300),
                    ));
                }
                UserAction::Quit => {
                    running.store(false, Ordering::Relaxed);
                }
            }
        }

        let accel = sensor.read_accel();
        let switched = state.update(accel, dt);
        if switched {
            sound.play(SoundCue::ModeSwitch);
            toast = Some((
                format!("AUTO · {}", state.layout.mode_tag()),
                Instant::now() + Duration::from_millis(1100),
            ));
        }

        let err_deg = if state.layout.is_flat() {
            state.primary_deg.hypot(state.secondary_deg)
        } else {
            state.primary_deg.abs()
        };
        sound.update_level_audio(err_deg, state.is_level, state.held);

        let toast_msg = match &toast {
            Some((msg, until)) if Instant::now() < *until => Some(msg.as_str()),
            _ => {
                toast = None;
                None
            }
        };

        let canvas = renderer.render(cfg.style, &state, sound.enabled(), toast_msg);
        if let Some(fb_dev) = fb.as_mut() {
            fb_dev.present(&canvas.buf, state.layout);
        }

        let elapsed = loop_start.elapsed();
        if elapsed < frame_period {
            thread::sleep(frame_period - elapsed);
        }
    }
}

#[cfg(unix)]
fn install_signal_handlers(running: Arc<AtomicBool>) {
    // Minimal zero-dependency SIGINT/SIGTERM handler via POSIX libc externs.
    use std::sync::OnceLock;
    static FLAG: OnceLock<Arc<AtomicBool>> = OnceLock::new();
    let _ = FLAG.set(running);

    extern "C" fn handle_sig(_sig: i32) {
        if let Some(flag) = FLAG.get() {
            flag.store(false, Ordering::Relaxed);
        }
    }

    unsafe extern "C" {
        fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
    }
    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;
    unsafe {
        signal(SIGINT, handle_sig);
        signal(SIGTERM, handle_sig);
    }
}

#[cfg(not(unix))]
fn install_signal_handlers(_running: Arc<AtomicBool>) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_all_styles_and_orientations_cleanly() {
        let mut renderer = Renderer::new();
        for style in 0..STYLE_COUNT {
            for (layout, r, p) in [
                (ActiveLayout::Flat, 0.2, -0.3),
                (ActiveLayout::Horiz0, 0.0, 0.1),
                (ActiveLayout::Vert90, -1.4, 0.2),
            ] {
                let mut state = LevelState::new(OrientationSetting::Auto, layout);
                state.snap_for_preview(layout, r, p);
                let canvas = renderer.render(style, &state, true, None);
                let (ew, eh) = imu::canvas_dims(layout);
                assert_eq!(canvas.w, ew);
                assert_eq!(canvas.h, eh);
                assert_eq!(canvas.buf.len(), ew * eh * 3);
            }
        }
    }

    #[test]
    fn auto_orientation_detects_flat_horiz_vert() {
        let mut st = LevelState::new(OrientationSetting::Auto, ActiveLayout::Flat);
        // Flat (+az = 9.8)
        st.update([0.0, 0.0, 9.81], 0.016);
        assert_eq!(st.layout, ActiveLayout::Flat);
        assert!(st.is_level);

        // Tilted 3 degrees right in Flat mode
        st.update([0.52, 0.0, 9.79], 0.016);
        assert!(st.primary_deg > 2.5 && st.primary_deg < 3.5);
        assert!(!st.is_level);
    }
}
