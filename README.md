# IMU (`cp0-imu`) — 5-Material Skeuomorphic Spirit Level for CardputerZero

<p align="center">
  <img src="share/images/cp0-imu.png" width="96" alt="IMU Spirit Level icon" />
</p>

A zero-dependency native Rust 60 FPS physical bubble level built specifically for M5Stack CardputerZero's `320×170` LCD, built-in `BMI270` IMU (`/sys/bus/iio/devices`), `/dev/input/cardputer-zero-internal` keyboard, and `ES8389` speaker.

## Screenshots (5 Materials × 3 Auto-XYZ Orientations)

![5x3 Material Matrix](store/screenshots/00_matrix_5x3.png)

| Wood (Flat / Horiz) | Tool Plastic (Flat / Horiz) | Brass (Flat / Horiz) |
| :---: | :---: | :---: |
| ![Wood Flat](store/screenshots/01_wood_z_flat.png) | ![Plastic Flat](store/screenshots/02_plastic_z_flat.png) | ![Brass Flat](store/screenshots/03_brass_z_flat.png) |
| ![Wood Horiz](store/screenshots/01_wood_x_horiz.png) | ![Plastic Horiz](store/screenshots/02_plastic_x_horiz.png) | ![Brass Horiz](store/screenshots/03_brass_x_horiz.png) |

| Aluminum (Flat / Horiz) | Carbon Fiber (Flat / Horiz) | Vertical Plumb (`170×320`) |
| :---: | :---: | :---: |
| ![Aluminum Flat](store/screenshots/04_aluminum_z_flat.png) | ![Carbon Flat](store/screenshots/05_carbon_z_flat.png) | ![Wood Vert](store/screenshots/01_wood_y_vert.png) |
| ![Aluminum Horiz](store/screenshots/04_aluminum_x_horiz.png) | ![Carbon Horiz](store/screenshots/05_carbon_x_horiz.png) | ![Carbon Vert](store/screenshots/05_carbon_y_vert.png) |

## 5 Cohesive Material Styles × 3 XYZ Orientations (15 Instruments)

Switch live with `4` / `C` / `→` (or `Z` / `←`):

1. **Wood (木质)** — Hand-oiled American walnut hardwood + solid brushed brass end-caps & slotted screws + glowing amber-honey vials + warm bronze readout.
2. **Tool Plastic (工具塑料)** — High-visibility safety-yellow molded ABS + matte black ribbed TPR shock bumpers + authentic reflective monochrome grey-green LCD (with ghost `88.8` segments) + fluorescent yellow-green vials.
3. **Brass (黄铜)** — Pure satin-brushed solid antique brass slab + knurled solid brass bezels & collars + heritage pale celadon-emerald fluid + drifting micro-bubble.
4. **Aluminum (铝材)** — CNC-milled raw 6061 silver billet + laser-engraved millimeter ruler ticks + stainless hex bolts + machinist cobalt-ice blue vials + ice-white OLED.
5. **Carbon Fiber (碳纤维)** — Procedural 2×2 twill matte woven carbon fiber + dark titanium frame + vermilion-orange perimeter ruler ticks & reticle + sapphire cyan vials over milled silver scoop.

Every material shares a strictly unified visual language across all 3 automatic XYZ orientations (`5` / `Tab` cycles `Auto → Flat → Horiz → Vert`):
- **Z · Flat (`320×170`)**: 2D circular bullseye dome (`X` & `Y` dual-axis tilt).
- **X · Horizontal (`320×170`)**: Horizontal bar level with automatic `0° / 180°` upside-down rotation.
- **Y · Vertical Plumb (`170×320`)**: Gravity-rotated portrait plumb level (`90° / 270°`) with transverse plumb vial + auxiliary bullseye + 2-row keypad.

## Smart Acoustic Level Guidance (`8` / `M`)

- **Level Lock Chime**: dual-harmonic crystal bell after 140ms steady within `±0.35°` (1D) / `±0.45°` (2D), re-arming past `1.1°`.
- **Motion-Gated Approach Ticks**: rising-pitch guidance ticks inside `0.45°..4.2°` while actively tilting; silent when resting stationary.
- **Zero-Clipping ES8389 Tuning**: conservative PCM peak (`<= 0.26`) with smooth attack/release envelopes over PipeWire (`pw-cat`) and ALSA (`aplay`) fallback.

## Controls

| Key | Action |
|---|---|
| `4` / `C` / `→` (`Z` / `←`) | Next / Previous material style (`Wood → Plastic → Brass → Aluminum → Carbon`) |
| `5` / `Tab` | Cycle orientation (`Auto → Flat → Horiz → Vert`) |
| `6` (short) / `R` | Toggle relative Zero (`0.0°` at current slope) |
| `6` (hold 1.1s) / `K` | Calibrate true-level gravity bias (`~/.config/cp0-imu/settings.ini`) |
| `7` / `Enter` / `Space` | Freeze / Hold reading |
| `8` / `M` | Toggle sound guidance |
| `Esc` / `Q` | Quit back to APPLaunch |

## Building the ARM64 `.deb`

```bash
./packaging/build_deb.sh
```

Produces `dist/cp0-imu_0.2.0-m5stack1_arm64.deb`.
