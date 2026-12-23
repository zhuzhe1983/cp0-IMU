//! Real-time continuous streaming acoustic level guidance engine tuned for CardputerZero's ES8389.
//!
//! Uses a single persistent PipeWire (`pw-cat`) / ALSA (`aplay`) raw PCM stream so pitch,
//! pulse rate, and steady-tone transitions are phase-continuous, zero-click, and zero-latency:
//!
//! - **1D Modes (Horizontal / Vertical Plumb)**:
//!   - `|angle| > 12°`: silent.
//!   - `0.35° < |angle| <= 12°`: parking-radar / laser-level style sonar beeps whose repetition
//!     rate accelerates smoothly from ~1.6 Hz (far) up to ~13.5 Hz (very close) while pitch rises
//!     from 520 Hz to 980 Hz.
//!   - `|angle| <= 0.35°` (dead level `0.0°`): transitions seamlessly into a continuous steady
//!     crystal tone (`1046.5 Hz` C6 with warm harmonic shimmer) for as long as level is held.
//!
//! - **2D Flat Mode (Bullseye X + Y Dual-Axis Guidance)**:
//!   - **X-axis (Left–Right)** drives a warm lower voice (`330..500 Hz` pulsing -> steady `523.25 Hz` C5 when `|X| <= 0.45°`).
//!   - **Y-axis (Front–Back)** drives a bright upper voice (`620..760 Hz` pulsing -> steady `783.99 Hz` G5 when `|Y| <= 0.45°`).
//!   - When BOTH X and Y are level, the two steady tones fuse with a soft `1046.5 Hz` (C6)
//!     octave harmonic into a continuous, crystal-clear chord.
//!
//! - **UI Feedback Cues**: mechanical key click, mode switch detent, zero/hold/calibrate chimes
//!   are mixed directly into the same stream with conservative ES8389-safe peak (`<= 0.24`).

use std::f32::consts::TAU;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const SAMPLE_RATE: u32 = 24_000;
const CHUNK_SAMPLES: usize = 384; // 16ms real-time audio quantum
const ACTIVE_RANGE_DEG: f32 = 12.0;
const LOCK_1D_DEG: f32 = 0.35;
const LOCK_2D_AXIS_DEG: f32 = 0.45;

#[derive(Clone, Copy, Debug)]
pub enum SoundCue {
    KeyClick,
    ModeSwitch,
    ConfirmUp,
    ConfirmDown,
    Calibrated,
}

#[derive(Clone, Copy)]
struct SharedState {
    enabled: bool,
    held: bool,
    is_2d: bool,
    primary_deg: f32,
    secondary_deg: f32,
    pending_cue: Option<SoundCue>,
}

impl Default for SharedState {
    fn default() -> Self {
        Self {
            enabled: true,
            held: false,
            is_2d: false,
            primary_deg: 90.0,
            secondary_deg: 90.0,
            pending_cue: None,
        }
    }
}

pub struct SoundEngine {
    enabled: bool,
    shared: Arc<Mutex<SharedState>>,
    stop: Arc<AtomicBool>,
}

impl Drop for SoundEngine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl SoundEngine {
    pub fn start(enabled: bool) -> Self {
        let shared = Arc::new(Mutex::new(SharedState {
            enabled,
            ..SharedState::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));

        if let Some(backend) = detect_audio_backend() {
            let shared_bg = Arc::clone(&shared);
            let stop_bg = Arc::clone(&stop);
            let _ = thread::Builder::new()
                .name("cp0-imu-audio".into())
                .spawn(move || audio_thread_loop(backend, shared_bg, stop_bg));
        }

        Self {
            enabled,
            shared,
            stop,
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
        if let Ok(mut st) = self.shared.lock() {
            st.enabled = on;
            if on {
                st.pending_cue = Some(SoundCue::ConfirmUp);
            }
        }
    }

    pub fn play(&self, cue: SoundCue) {
        if !self.enabled {
            return;
        }
        if let Ok(mut st) = self.shared.lock() {
            st.pending_cue = Some(cue);
        }
    }

    /// Update continuous radar / dual-axis acoustic parameters every frame (~60 Hz).
    pub fn update_level_audio(
        &mut self,
        primary_deg: f32,
        secondary_deg: f32,
        is_2d: bool,
        held: bool,
    ) {
        if let Ok(mut st) = self.shared.lock() {
            st.enabled = self.enabled;
            st.held = held;
            st.is_2d = is_2d;
            st.primary_deg = primary_deg;
            st.secondary_deg = secondary_deg;
        }
    }
}

/// Phase-continuous single-axis radar/lock voice.
struct RadarVoice {
    osc_phase: f32,
    harm_phase: f32,
    pulse_phase: f32,
    smooth_freq: f32,
    smooth_amp: f32,
}

impl RadarVoice {
    fn new(init_freq: f32) -> Self {
        Self {
            osc_phase: 0.0,
            harm_phase: 0.0,
            pulse_phase: 0.0,
            smooth_freq: init_freq,
            smooth_amp: 0.0,
        }
    }

    /// Generate one sample for an axis error `err_abs` in degrees.
    #[allow(clippy::too_many_arguments)]
    fn next_sample(
        &mut self,
        err_abs: f32,
        lock_deg: f32,
        freq_far: f32,
        freq_near: f32,
        freq_lock: f32,
        rate_far_hz: f32,
        rate_near_hz: f32,
        gain: f32,
        active: bool,
    ) -> f32 {
        let dt = 1.0 / SAMPLE_RATE as f32;
        let (target_freq, target_amp) = if !active || err_abs > ACTIVE_RANGE_DEG {
            self.pulse_phase = 0.0;
            (freq_far, 0.0)
        } else if err_abs <= lock_deg {
            // Dead level -> continuous steady lock tone!
            self.pulse_phase = 0.0;
            (freq_lock, gain)
        } else {
            // Accelerating proximity beeps: closer to 0 -> faster repetition & higher pitch.
            let closeness = (1.0 - (err_abs - lock_deg) / (ACTIVE_RANGE_DEG - lock_deg)).clamp(0.0, 1.0);
            let curve = closeness.powf(1.45);
            let rate = rate_far_hz + (rate_near_hz - rate_far_hz) * curve;
            let freq = freq_far + (freq_near - freq_far) * curve;

            self.pulse_phase = (self.pulse_phase + rate * dt) % 1.0;

            // Smooth cosine-edged beep window (duty increases gently from 34% to 56% as it speeds up)
            let duty = 0.34 + 0.22 * curve;
            let edge = 0.06_f32.min(duty * 0.3);
            let gate = if self.pulse_phase < duty {
                let atk = (self.pulse_phase / edge).min(1.0);
                let rel = ((duty - self.pulse_phase) / edge).min(1.0);
                let w = atk.min(rel);
                // Smooth half-cosine S-curve
                0.5 - 0.5 * (w * std::f32::consts::PI).cos()
            } else {
                0.0
            };
            (freq, gain * (0.68 + 0.32 * closeness) * gate)
        };

        // Smooth pitch & amplitude to guarantee zero clicks/pops even across rapid tilts
        self.smooth_freq += (target_freq - self.smooth_freq) * 0.015;
        self.smooth_amp += (target_amp - self.smooth_amp) * 0.04;

        self.osc_phase = (self.osc_phase + TAU * self.smooth_freq * dt) % TAU;
        self.harm_phase = (self.harm_phase + TAU * self.smooth_freq * 2.0 * dt) % TAU;

        if self.smooth_amp < 1e-4 {
            return 0.0;
        }
        (0.84 * self.osc_phase.sin() + 0.16 * self.harm_phase.sin()) * self.smooth_amp
    }
}

struct LiveStream {
    child: Child,
    stdin: ChildStdin,
}

impl LiveStream {
    fn open(backend: &AudioBackend) -> Option<Self> {
        let mut cmd = match backend {
            AudioBackend::PipeWire {
                program,
                runtime_dir,
            } => {
                let mut c = Command::new(program);
                c.args([
                    "--playback",
                    "--rate",
                    "24000",
                    "--channels",
                    "1",
                    "--format",
                    "s16",
                    "--raw",
                    "--latency",
                    "20ms",
                    "-",
                ]);
                c.env("XDG_RUNTIME_DIR", runtime_dir);
                c
            }
            AudioBackend::Alsa { program } => {
                let mut c = Command::new(program);
                c.args(["-q", "-f", "S16_LE", "-r", "24000", "-c", "1", "-t", "raw"]);
                c
            }
        };
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdin = child.stdin.take()?;
        Some(Self { child, stdin })
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> bool {
        self.stdin.write_all(bytes).is_ok()
    }
}

impl Drop for LiveStream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn audio_thread_loop(
    backend: AudioBackend,
    shared: Arc<Mutex<SharedState>>,
    stop: Arc<AtomicBool>,
) {
    let mut voice_1d = RadarVoice::new(660.0);
    let mut voice_x = RadarVoice::new(440.0);
    let mut voice_y = RadarVoice::new(700.0);
    let mut chord_phase = 0.0_f32;
    let mut chord_amp = 0.0_f32;

    let mut cue_buf: Vec<f32> = Vec::new();
    let mut cue_pos: usize = 0;

    let mut stream: Option<LiveStream> = None;
    let mut last_audible = Instant::now() - Duration::from_secs(10);
    let mut bytes = Vec::with_capacity(CHUNK_SAMPLES * 2);

    let chunk_dur = Duration::from_micros((CHUNK_SAMPLES as u64 * 1_000_000) / SAMPLE_RATE as u64);

    while !stop.load(Ordering::Relaxed) {
        let tick = Instant::now();
        let snap = {
            let Ok(mut st) = shared.lock() else {
                break;
            };
            let s = *st;
            st.pending_cue = None;
            s
        };

        if let Some(cue) = snap.pending_cue {
            cue_buf = synthesize_ui_cue(cue);
            cue_pos = 0;
        }

        let radar_active = snap.enabled && !snap.held;
        let has_cue = cue_pos < cue_buf.len();
        let in_range = radar_active
            && if snap.is_2d {
                snap.primary_deg.abs() <= ACTIVE_RANGE_DEG
                    || snap.secondary_deg.abs() <= ACTIVE_RANGE_DEG
            } else {
                snap.primary_deg.abs() <= ACTIVE_RANGE_DEG
            };

        if has_cue || in_range {
            last_audible = Instant::now();
            if stream.is_none() {
                stream = LiveStream::open(&backend);
            }
        } else if stream.is_some() && last_audible.elapsed() > Duration::from_millis(1400) {
            // Release PipeWire playback sink gracefully after 1.4s of full silence.
            stream = None;
        }

        if let Some(st) = stream.as_mut() {
            bytes.clear();
            let dt = 1.0 / SAMPLE_RATE as f32;
            let both_2d_locked = radar_active
                && snap.is_2d
                && snap.primary_deg.abs() <= LOCK_2D_AXIS_DEG
                && snap.secondary_deg.abs() <= LOCK_2D_AXIS_DEG;

            for _ in 0..CHUNK_SAMPLES {
                let radar = if snap.is_2d {
                    // Two distinct musical voices: X = lower C5 register, Y = upper G5 register
                    let sx = voice_x.next_sample(
                        snap.primary_deg.abs(),
                        LOCK_2D_AXIS_DEG,
                        330.0,
                        500.0,
                        523.25, // C5 steady lock
                        1.5,
                        11.5,
                        0.115,
                        radar_active,
                    );
                    let sy = voice_y.next_sample(
                        snap.secondary_deg.abs(),
                        LOCK_2D_AXIS_DEG,
                        620.0,
                        760.0,
                        783.99, // G5 steady lock (perfect fifth!)
                        1.5,
                        11.5,
                        0.105,
                        radar_active,
                    );
                    // Gentle C6 octave sparkle when BOTH X and Y are dead level!
                    let tgt_c = if both_2d_locked { 0.055 } else { 0.0 };
                    chord_amp += (tgt_c - chord_amp) * 0.012;
                    chord_phase = (chord_phase + TAU * 1046.5 * dt) % TAU;
                    let sc = chord_phase.sin() * chord_amp;
                    // Decay 1D voice cleanly while in 2D mode
                    let _ = voice_1d.next_sample(90.0, LOCK_1D_DEG, 520.0, 980.0, 1046.5, 1.6, 13.5, 0.0, false);
                    sx + sy + sc
                } else {
                    // 1D Horizontal / Vertical Plumb radar -> continuous C6 steady tone at 0.0 deg
                    let s1 = voice_1d.next_sample(
                        snap.primary_deg.abs(),
                        LOCK_1D_DEG,
                        520.0,
                        980.0,
                        1046.5, // C6 steady continuous tone
                        1.6,
                        13.5,
                        0.175,
                        radar_active,
                    );
                    let _ = voice_x.next_sample(90.0, LOCK_2D_AXIS_DEG, 330.0, 500.0, 523.25, 1.5, 11.5, 0.0, false);
                    let _ = voice_y.next_sample(90.0, LOCK_2D_AXIS_DEG, 620.0, 760.0, 783.99, 1.5, 11.5, 0.0, false);
                    chord_amp *= 0.99;
                    s1
                };

                let ui = if cue_pos < cue_buf.len() {
                    let v = cue_buf[cue_pos];
                    cue_pos += 1;
                    v
                } else {
                    0.0
                };

                // Soft limiter keeping ES8389 peak cleanly <= 0.24 full-scale (zero distortion)
                let mixed = (radar + ui).clamp(-0.24, 0.24);
                let sample = (mixed * 32767.0) as i16;
                bytes.extend_from_slice(&sample.to_le_bytes());
            }

            if !st.write_bytes(&bytes) {
                stream = None;
            }
        } else {
            thread::sleep(chunk_dur);
            continue;
        }

        let elapsed = tick.elapsed();
        if elapsed < chunk_dur {
            thread::sleep(chunk_dur - elapsed);
        }
    }
}

enum AudioBackend {
    PipeWire {
        program: PathBuf,
        runtime_dir: PathBuf,
    },
    Alsa {
        program: PathBuf,
    },
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            let p = dir.join(bin);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let fallback = PathBuf::from("/usr/bin").join(bin);
    fallback.is_file().then_some(fallback)
}

fn detect_audio_backend() -> Option<AudioBackend> {
    if let Some(pw) = find_in_path("pw-cat") {
        let rt = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("/run/user/1000"));
        if rt.join("pipewire-0").exists() {
            return Some(AudioBackend::PipeWire {
                program: pw,
                runtime_dir: rt,
            });
        }
    }
    find_in_path("aplay").map(|program| AudioBackend::Alsa { program })
}

fn synthesize_ui_cue(cue: SoundCue) -> Vec<f32> {
    match cue {
        SoundCue::KeyClick => {
            let dur = 0.014;
            let n = (SAMPLE_RATE as f32 * dur) as usize;
            (0..n)
                .map(|i| {
                    let t = i as f32 / SAMPLE_RATE as f32;
                    let atk = (t / 0.0012).min(1.0);
                    let rel = ((dur - t) / 0.003).clamp(0.0, 1.0);
                    let env = atk * rel * (-t * 320.0).exp();
                    (0.7 * (TAU * 1650.0 * t).sin() + 0.3 * (TAU * 720.0 * t).sin()) * env * 0.14
                })
                .collect()
        }
        SoundCue::ModeSwitch => {
            let dur = 0.032;
            let n = (SAMPLE_RATE as f32 * dur) as usize;
            (0..n)
                .map(|i| {
                    let t = i as f32 / SAMPLE_RATE as f32;
                    let atk = (t / 0.003).min(1.0);
                    let rel = ((dur - t) / 0.004).clamp(0.0, 1.0);
                    let env = atk * rel * (-t * 110.0).exp();
                    let f = 420.0 + 260.0 * (t / dur);
                    (TAU * f * t).sin() * env * 0.15
                })
                .collect()
        }
        SoundCue::ConfirmUp => two_note_chime(660.0, 990.0, 0.18),
        SoundCue::ConfirmDown => two_note_chime(784.0, 523.25, 0.16),
        SoundCue::Calibrated => {
            let mut a = two_note_chime(659.25, 880.0, 0.17);
            a.extend_from_slice(&two_note_chime(1046.5, 1318.5, 0.18));
            a
        }
    }
}

fn two_note_chime(f1: f32, f2: f32, gain: f32) -> Vec<f32> {
    let note_len = (SAMPLE_RATE as f32 * 0.052) as usize;
    let gap = (SAMPLE_RATE as f32 * 0.014) as usize;
    let tail = (SAMPLE_RATE as f32 * 0.090) as usize;
    let mut out = Vec::with_capacity(note_len + gap + tail);
    for i in 0..note_len {
        let t = i as f32 / SAMPLE_RATE as f32;
        let rel = ((0.052 - t) / 0.005).clamp(0.0, 1.0);
        let env = (t / 0.004).min(1.0) * rel * (-t * 48.0).exp();
        out.push((TAU * f1 * t).sin() * env * gain);
    }
    out.resize(note_len + gap, 0.0);
    for i in 0..tail {
        let t = i as f32 / SAMPLE_RATE as f32;
        let rel = ((0.090 - t) / 0.006).clamp(0.0, 1.0);
        let env = (t / 0.004).min(1.0) * rel * (-t * 32.0).exp();
        out.push((TAU * f2 * t).sin() * env * gain);
    }
    out
}
