//! Tactile & acoustic spirit-level sound synthesizer tuned for CardputerZero's ES8389 speaker.
//!
//! Plays clean, zero-pop soft-envelope tones asynchronously over PipeWire (`pw-cat`)
//! with ALSA (`aplay`) fallback:
//! - Level lock-in: delicate dual-harmonic glass crystal chime when settling within +/-0.35 deg
//!   (with smart hysteresis so resting near the boundary never spams).
//! - Guided approach ticks: subtle soft wood/sonar ticks whose pitch rises as you actively
//!   tilt toward 0.0 deg inside 0.5..4.0 deg (automatically quiet when device is stationary!).
//! - Tactile mechanical micro-switch detent on button presses & orientation switches.
//! - Rising/falling two-tone confirmation chimes for Zero / Hold / Calibrate.

use std::f32::consts::TAU;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, SyncSender};
use std::thread;
use std::time::{Duration, Instant};

const SAMPLE_RATE: u32 = 24_000;

#[derive(Clone, Copy, Debug)]
pub enum SoundCue {
    LevelLock,
    ProximityTick { closeness: f32 }, // 0.0 (far ~4 deg) .. 1.0 (near ~0.4 deg)
    KeyClick,
    ModeSwitch,
    ConfirmUp,
    ConfirmDown,
    Calibrated,
}

pub struct SoundEngine {
    enabled: bool,
    tx: Option<SyncSender<SoundCue>>,
    // Level chime state machine (hysteresis + settle time)
    level_armed: bool,
    in_level_since: Option<Instant>,
    // Proximity tick tracking (only ticks while actively approaching level!)
    last_angle_abs: f32,
    last_motion_at: Instant,
    last_tick_at: Instant,
}

impl SoundEngine {
    pub fn start(enabled: bool) -> Self {
        let (tx, rx) = mpsc::sync_channel::<SoundCue>(6);
        let backend = detect_audio_backend();
        if let Some(backend) = backend {
            let _ = thread::Builder::new()
                .name("cp0-imu-audio".into())
                .spawn(move || {
                    for cue in rx {
                        let pcm = synthesize_cue(cue);
                        play_pcm(&backend, &pcm);
                    }
                });
        }
        Self {
            enabled,
            tx: Some(tx),
            level_armed: false,
            in_level_since: None,
            last_angle_abs: 90.0,
            last_motion_at: Instant::now() - Duration::from_secs(5),
            last_tick_at: Instant::now() - Duration::from_secs(5),
        }
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
        if on {
            self.play(SoundCue::ConfirmUp);
        }
    }

    pub fn play(&self, cue: SoundCue) {
        if !self.enabled {
            return;
        }
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(cue);
        }
    }

    /// Call every frame (~60Hz) with the active error magnitude in degrees (`0.0` = dead level).
    pub fn update_level_audio(&mut self, error_deg: f32, is_level: bool, held: bool) {
        if held || !self.enabled {
            self.in_level_since = None;
            return;
        }
        let now = Instant::now();

        // Detect active hand movement so a stationary device sitting on a 2-deg desk stays silent.
        let delta = (error_deg - self.last_angle_abs).abs();
        let approaching = error_deg < self.last_angle_abs - 0.015;
        if delta > 0.04 {
            self.last_motion_at = now;
        }
        self.last_angle_abs = error_deg;

        // Hysteresis re-arm once tilted away past 1.1 deg.
        if error_deg > 1.1 {
            self.level_armed = true;
        }

        if is_level {
            match self.in_level_since {
                None => self.in_level_since = Some(now),
                Some(since) if self.level_armed && now.duration_since(since) >= Duration::from_millis(140) => {
                    self.level_armed = false;
                    self.play(SoundCue::LevelLock);
                }
                _ => {}
            }
            return;
        }
        self.in_level_since = None;

        // Gentle rising proximity ticks while actively leveling within 0.45..4.2 degrees.
        if error_deg > 0.45
            && error_deg <= 4.2
            && (approaching || now.duration_since(self.last_motion_at) < Duration::from_millis(260))
        {
            let closeness = (1.0 - (error_deg - 0.45) / 3.75).clamp(0.0, 1.0);
            let interval_ms = (340.0 - 180.0 * closeness) as u64;
            if now.duration_since(self.last_tick_at) >= Duration::from_millis(interval_ms) {
                self.last_tick_at = now;
                self.play(SoundCue::ProximityTick { closeness });
            }
        }
    }
}

enum AudioBackend {
    PipeWire { program: PathBuf, runtime_dir: PathBuf },
    Alsa { program: PathBuf },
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

fn play_pcm(backend: &AudioBackend, samples: &[i16]) {
    let mut cmd = match backend {
        AudioBackend::PipeWire { program, runtime_dir } => {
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
                "30ms",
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
    let Ok(mut child) = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let mut bytes = Vec::with_capacity(samples.len() * 2);
        for &s in samples {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        let _ = stdin.write_all(&bytes);
    }
    let _ = child.wait();
}

/// Synthesize warm, zero-clipping PCM tones (max peak <= 0.28 full-scale for ES8389 clarity).
fn synthesize_cue(cue: SoundCue) -> Vec<i16> {
    match cue {
        SoundCue::LevelLock => {
            // Delicate crystal glass bell: C6 (1046.5Hz) + G6 (1568Hz) + faint C7 shimmer.
            let dur = 0.165;
            let n = (SAMPLE_RATE as f32 * dur) as usize;
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                let t = i as f32 / SAMPLE_RATE as f32;
                let atk = (t / 0.006).min(1.0);
                let rel = ((dur - t) / 0.006).clamp(0.0, 1.0);
                let env1 = atk * rel * (-t * 24.0).exp();
                let env2 = atk * rel * (-t * 36.0).exp();
                let s = 0.60 * (TAU * 1046.5 * t).sin() * env1
                    + 0.30 * (TAU * 1568.0 * t).sin() * env2
                    + 0.10 * (TAU * 2093.0 * t).sin() * env2;
                out.push((s * 0.26 * 32767.0) as i16);
            }
            out
        }
        SoundCue::ProximityTick { closeness } => {
            // Subtle rising wooden/optical blip as you approach 0.0 deg.
            let freq = 540.0 + 380.0 * closeness;
            let dur = 0.026;
            let n = (SAMPLE_RATE as f32 * dur) as usize;
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                let t = i as f32 / SAMPLE_RATE as f32;
                let atk = (t / 0.0025).min(1.0);
                let rel = ((dur - t) / 0.004).clamp(0.0, 1.0);
                let env = atk * rel * (-t * 145.0).exp();
                let s = (TAU * freq * t).sin() * env;
                out.push((s * (0.11 + 0.07 * closeness) * 32767.0) as i16);
            }
            out
        }
        SoundCue::KeyClick => {
            // Crisp 14ms tactile mechanical micro-switch detent.
            let dur = 0.014;
            let n = (SAMPLE_RATE as f32 * dur) as usize;
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                let t = i as f32 / SAMPLE_RATE as f32;
                let atk = (t / 0.0012).min(1.0);
                let rel = ((dur - t) / 0.003).clamp(0.0, 1.0);
                let env = atk * rel * (-t * 320.0).exp();
                let s = (0.7 * (TAU * 1650.0 * t).sin() + 0.3 * (TAU * 720.0 * t).sin()) * env;
                out.push((s * 0.15 * 32767.0) as i16);
            }
            out
        }
        SoundCue::ModeSwitch => {
            // Soft mechanical rotary-dial detent.
            let dur = 0.032;
            let n = (SAMPLE_RATE as f32 * dur) as usize;
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                let t = i as f32 / SAMPLE_RATE as f32;
                let atk = (t / 0.003).min(1.0);
                let rel = ((dur - t) / 0.004).clamp(0.0, 1.0);
                let env = atk * rel * (-t * 110.0).exp();
                let f = 420.0 + 260.0 * (t / dur);
                let s = (TAU * f * t).sin() * env;
                out.push((s * 0.16 * 32767.0) as i16);
            }
            out
        }
        SoundCue::ConfirmUp => two_note_chime(660.0, 990.0, 0.22),
        SoundCue::ConfirmDown => two_note_chime(784.0, 523.25, 0.20),
        SoundCue::Calibrated => {
            let mut a = two_note_chime(659.25, 880.0, 0.20);
            let b = synthesize_cue(SoundCue::LevelLock);
            a.extend_from_slice(&b);
            a
        }
    }
}

fn two_note_chime(f1: f32, f2: f32, gain: f32) -> Vec<i16> {
    let note_len = (SAMPLE_RATE as f32 * 0.055) as usize;
    let gap = (SAMPLE_RATE as f32 * 0.015) as usize;
    let tail = (SAMPLE_RATE as f32 * 0.095) as usize;
    let mut out = Vec::with_capacity(note_len + gap + tail);
    for i in 0..note_len {
        let t = i as f32 / SAMPLE_RATE as f32;
        let env = (t / 0.004).min(1.0) * (-t * 48.0).exp();
        out.push(((TAU * f1 * t).sin() * env * gain * 32767.0) as i16);
    }
    out.resize(note_len + gap, 0);
    for i in 0..tail {
        let t = i as f32 / SAMPLE_RATE as f32;
        let env = (t / 0.004).min(1.0) * (-t * 32.0).exp();
        out.push(((TAU * f2 * t).sin() * env * gain * 32767.0) as i16);
    }
    out
}
