//! Direct 320x170 RGB565 Linux framebuffer writer with orientation-aware rotation blitting.

use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::imu::ActiveLayout;

pub const FB_W: usize = 320;
pub const FB_H: usize = 170;

pub struct Framebuffer {
    file: File,
    stride: usize,
    out_buf: Vec<u8>,
}

impl Framebuffer {
    pub fn open() -> Option<Self> {
        let (path, stride) = detect_fb()?;
        let file = OpenOptions::new().write(true).open(path).ok()?;
        let out_buf = vec![0u8; stride * FB_H];
        Some(Self {
            file,
            stride,
            out_buf,
        })
    }

    /// Blit a logical RGB888 canvas (320x170 landscape or 170x320 portrait) to the
    /// physical 320x170 RGB565 framebuffer with exact gravity-matched rotation.
    pub fn present(&mut self, rgb: &[u8], layout: ActiveLayout) {
        match layout {
            ActiveLayout::Flat | ActiveLayout::Horiz0 => {
                for y in 0..FB_H {
                    let row_off = y * self.stride;
                    for x in 0..FB_W {
                        let si = (y * FB_W + x) * 3;
                        let px = rgb888_to_565(rgb[si], rgb[si + 1], rgb[si + 2]).to_le_bytes();
                        let di = row_off + x * 2;
                        self.out_buf[di] = px[0];
                        self.out_buf[di + 1] = px[1];
                    }
                }
            }
            ActiveLayout::Horiz180 => {
                for y in 0..FB_H {
                    let fy = FB_H - 1 - y;
                    let row_off = fy * self.stride;
                    for x in 0..FB_W {
                        let fx = FB_W - 1 - x;
                        let si = (y * FB_W + x) * 3;
                        let px = rgb888_to_565(rgb[si], rgb[si + 1], rgb[si + 2]).to_le_bytes();
                        let di = row_off + fx * 2;
                        self.out_buf[di] = px[0];
                        self.out_buf[di + 1] = px[1];
                    }
                }
            }
            ActiveLayout::Vert90 => {
                // Logical 170x320 portrait -> physical 320x170 with right edge pointing UP:
                // portrait top (py=0) -> fx=319, portrait left (px=0) -> fy=0.
                const PW: usize = 170;
                const PH: usize = 320;
                for py in 0..PH {
                    let fx = FB_W - 1 - py;
                    for px in 0..PW {
                        let fy = px;
                        let si = (py * PW + px) * 3;
                        let c = rgb888_to_565(rgb[si], rgb[si + 1], rgb[si + 2]).to_le_bytes();
                        let di = fy * self.stride + fx * 2;
                        self.out_buf[di] = c[0];
                        self.out_buf[di + 1] = c[1];
                    }
                }
            }
            ActiveLayout::Vert270 => {
                // Logical 170x320 portrait -> physical 320x170 with left edge pointing UP:
                // portrait top (py=0) -> fx=0, portrait left (px=0) -> fy=169.
                const PW: usize = 170;
                const PH: usize = 320;
                for py in 0..PH {
                    let fx = py;
                    for px in 0..PW {
                        let fy = FB_H - 1 - px;
                        let si = (py * PW + px) * 3;
                        let c = rgb888_to_565(rgb[si], rgb[si + 1], rgb[si + 2]).to_le_bytes();
                        let di = fy * self.stride + fx * 2;
                        self.out_buf[di] = c[0];
                        self.out_buf[di + 1] = c[1];
                    }
                }
            }
        }
        let _ = self.file.seek(SeekFrom::Start(0));
        let _ = self.file.write_all(&self.out_buf);
    }
}

#[inline]
fn rgb888_to_565(r: u8, g: u8, b: u8) -> u16 {
    ((u16::from(r) & 0xF8) << 8) | ((u16::from(g) & 0xFC) << 3) | (u16::from(b) >> 3)
}

fn detect_fb() -> Option<(PathBuf, usize)> {
    let candidates = [
        std::env::var_os("APPLAUNCH_LINUX_FBDEV_DEVICE").map(PathBuf::from),
        std::env::var_os("LV_LINUX_FBDEV_DEVICE").map(PathBuf::from),
        Some(PathBuf::from("/dev/fb_lcd")),
        Some(PathBuf::from("/dev/fb0")),
    ];
    for cand in candidates.into_iter().flatten() {
        if !cand.exists() {
            continue;
        }
        let resolved = fs::canonicalize(&cand).unwrap_or_else(|_| cand.clone());
        let name = resolved.file_name().and_then(|n| n.to_str()).unwrap_or("fb0");
        let sys = Path::new("/sys/class/graphics").join(name);
        let stride = fs::read_to_string(sys.join("stride"))
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(FB_W * 2);
        return Some((resolved, stride));
    }
    None
}
