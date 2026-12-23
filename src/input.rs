//! Non-blocking Linux evdev keyboard reader for CardputerZero's internal keyboard
//! (`/dev/input/cardputer-zero-internal` / `tca8418c`).

use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::path::PathBuf;
use std::time::{Duration, Instant};

#[cfg(target_os = "linux")]
use std::os::unix::fs::OpenOptionsExt;

const EV_KEY: u16 = 0x01;

const KEY_ESC: u16 = 1;
const KEY_4: u16 = 5;
const KEY_5: u16 = 6;
const KEY_6: u16 = 7;
const KEY_7: u16 = 8;
const KEY_8: u16 = 9;
const KEY_TAB: u16 = 15;
const KEY_Q: u16 = 16;
const KEY_R: u16 = 19;
const KEY_ENTER: u16 = 28;
const KEY_K: u16 = 37;
const KEY_Z: u16 = 44;
const KEY_C: u16 = 46;
const KEY_M: u16 = 50;
const KEY_SPACE: u16 = 57;
const KEY_LEFT: u16 = 105;
const KEY_RIGHT: u16 = 106;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserAction {
    NextStyle,
    PrevStyle,
    CycleOrientation,
    ToggleZero,
    CalibrateHere,
    ToggleHold,
    ToggleSound,
    Quit,
}

pub struct InputReader {
    files: Vec<File>,
    key6_down_since: Option<Instant>,
    key6_long_fired: bool,
}

impl InputReader {
    pub fn open() -> Self {
        let mut files = Vec::new();
        for path in discover_keyboards() {
            if let Ok(f) = open_nonblock(&path) {
                files.push(f);
            }
        }
        Self {
            files,
            key6_down_since: None,
            key6_long_fired: false,
        }
    }

    pub fn poll(&mut self) -> Vec<UserAction> {
        let mut actions = Vec::new();
        let ev_size = std::mem::size_of::<isize>() * 2 + 8;
        let mut buf = [0u8; 24 * 16];

        for file in &mut self.files {
            loop {
                match file.read(&mut buf) {
                    Ok(n) if n >= ev_size => {
                        let count = n / ev_size;
                        for i in 0..count {
                            let off = i * ev_size;
                            let head = std::mem::size_of::<isize>() * 2;
                            let kind = u16::from_ne_bytes([buf[off + head], buf[off + head + 1]]);
                            let code = u16::from_ne_bytes([buf[off + head + 2], buf[off + head + 3]]);
                            let value = i32::from_ne_bytes([
                                buf[off + head + 4],
                                buf[off + head + 5],
                                buf[off + head + 6],
                                buf[off + head + 7],
                            ]);
                            if kind != EV_KEY {
                                continue;
                            }
                            if code == KEY_6 {
                                if value == 1 {
                                    self.key6_down_since = Some(Instant::now());
                                    self.key6_long_fired = false;
                                } else if value == 0 {
                                    if !self.key6_long_fired && self.key6_down_since.is_some() {
                                        actions.push(UserAction::ToggleZero);
                                    }
                                    self.key6_down_since = None;
                                    self.key6_long_fired = false;
                                }
                                continue;
                            }
                            if value != 1 {
                                continue;
                            }
                            match code {
                                KEY_4 | KEY_C | KEY_RIGHT => actions.push(UserAction::NextStyle),
                                KEY_Z | KEY_LEFT => actions.push(UserAction::PrevStyle),
                                KEY_5 | KEY_TAB => actions.push(UserAction::CycleOrientation),
                                KEY_R => actions.push(UserAction::ToggleZero),
                                KEY_K => actions.push(UserAction::CalibrateHere),
                                KEY_7 | KEY_ENTER | KEY_SPACE => actions.push(UserAction::ToggleHold),
                                KEY_8 | KEY_M => actions.push(UserAction::ToggleSound),
                                KEY_ESC | KEY_Q => actions.push(UserAction::Quit),
                                _ => {}
                            }
                        }
                    }
                    _ => break,
                }
            }
        }

        // Long-press Key 6 (1.1s) triggers persistent IMU zero-bias calibration.
        if let Some(since) = self.key6_down_since
            && !self.key6_long_fired
            && since.elapsed() >= Duration::from_millis(1100)
        {
            self.key6_long_fired = true;
            actions.push(UserAction::CalibrateHere);
        }

        actions
    }
}

fn open_nonblock(path: &PathBuf) -> std::io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(target_os = "linux")]
    opts.custom_flags(0x800); // O_NONBLOCK on Linux
    opts.open(path)
}

fn discover_keyboards() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let internal = PathBuf::from("/dev/input/cardputer-zero-internal");
    if internal.exists() {
        paths.push(internal);
        return paths;
    }
    if let Ok(entries) = fs::read_dir("/sys/class/input") {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if !name_str.starts_with("event") {
                continue;
            }
            let dev_name = fs::read_to_string(entry.path().join("device/name"))
                .unwrap_or_default()
                .to_ascii_lowercase();
            if dev_name.contains("tca8418") || dev_name.contains("keyboard") || dev_name.contains("kbd") {
                let p = PathBuf::from("/dev/input").join(name_str);
                if p.exists() {
                    paths.push(p);
                }
            }
        }
    }
    paths
}
