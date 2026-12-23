#!/bin/bash
set -euo pipefail

# Build a CardputerZero APPLaunch compliant arm64 .deb package for IMU (cp0-imu).
# Installs:
#   - /usr/share/APPLaunch/bin/cp0-imu
#   - /usr/share/APPLaunch/applications/cp0-imu.desktop (Name=IMU)
#   - /usr/share/APPLaunch/share/images/cp0-imu.png (256x256 icon)
#   - /usr/share/doc/cp0-imu/{copyright,LICENSE,README.md}

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PKG="cp0-imu"
VER="$(python3 -c "import json; print(json.load(open('$ROOT/app-builder.json'))['version'])")"
ARCH="arm64"
STAGE="$ROOT/build/deb-stage"
OUT_DIR="$ROOT/dist"
DEB="$OUT_DIR/${PKG}_${VER}_${ARCH}.deb"
RUST_BIN="$ROOT/target/aarch64-unknown-linux-gnu/release/cp0-imu"

if [ "${SKIP_CARGO_BUILD:-0}" != "1" ] || [ ! -x "$RUST_BIN" ]; then
    echo "[1/3] Building AArch64 release binary (cp0-imu)..."
    (
        cd "$ROOT"
        CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-unknown-linux-gnu-gcc \
        CC_aarch64_unknown_linux_gnu=aarch64-unknown-linux-gnu-gcc \
        cargo build --release --target aarch64-unknown-linux-gnu
    )
fi

echo "[2/3] Staging Debian package tree..."
rm -rf "$STAGE"
mkdir -p \
    "$STAGE/DEBIAN" \
    "$STAGE/usr/share/APPLaunch/applications" \
    "$STAGE/usr/share/APPLaunch/bin" \
    "$STAGE/usr/share/APPLaunch/share/images" \
    "$STAGE/usr/share/doc/$PKG" \
    "$OUT_DIR"

install -m 0755 "$RUST_BIN" "$STAGE/usr/share/APPLaunch/bin/cp0-imu"
if command -v aarch64-unknown-linux-gnu-strip >/dev/null 2>&1; then
    aarch64-unknown-linux-gnu-strip "$STAGE/usr/share/APPLaunch/bin/cp0-imu"
elif command -v aarch64-linux-gnu-strip >/dev/null 2>&1; then
    aarch64-linux-gnu-strip "$STAGE/usr/share/APPLaunch/bin/cp0-imu"
fi

install -m 0644 "$ROOT/applications/cp0-imu.desktop" "$STAGE/usr/share/APPLaunch/applications/cp0-imu.desktop"
install -m 0644 "$ROOT/share/images/cp0-imu.png" "$STAGE/usr/share/APPLaunch/share/images/cp0-imu.png"

cat > "$STAGE/usr/share/doc/$PKG/copyright" <<'EOF'
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: IMU (cp0-imu)
Source: https://github.com/zhuzhe1983/cp0-IMU

Files: *
Copyright: 2026 Zhu Zhe <1917345+zhuzhe1983@users.noreply.github.com>
License: MIT

See /usr/share/doc/cp0-imu/LICENSE for full license text.
EOF
install -m 0644 "$ROOT/LICENSE" "$STAGE/usr/share/doc/$PKG/LICENSE"
install -m 0644 "$ROOT/README.md" "$STAGE/usr/share/doc/$PKG/README.md"

INSTALLED_KB="$(du -sk "$STAGE/usr" | awk '{print $1}')"

cat > "$STAGE/DEBIAN/control" <<EOF
Package: ${PKG}
Version: ${VER}
Architecture: ${ARCH}
Maintainer: Zhu Zhe <1917345+zhuzhe1983@users.noreply.github.com>
Installed-Size: ${INSTALLED_KB}
Section: APPLaunch
Priority: optional
Depends: libc6
Recommends: pipewire-bin | alsa-utils
Homepage: https://github.com/zhuzhe1983/cp0-IMU
Description: Skeuomorphic 5-material spirit level (IMU) for CardputerZero
 Hyper-realistic 60 FPS physical bubble level powered by the built-in BMI270
 IMU sensor, featuring 5 cohesive physical styles (Wood, Tool Plastic, Brass,
 Aluminum, Carbon Fiber), consistent XYZ auto-orientation switching (Z-Flat,
 X-Horizontal 0/180, Y-Vertical 90/270), damped fluid bubble physics,
 calibration persistence, and zero-clipping acoustic level guidance.
EOF

echo "[3/3] Packing $DEB ..."
dpkg-deb --root-owner-group -Zxz -b "$STAGE" "$DEB"
ls -lh "$DEB"
shasum -a 256 "$DEB" "$STAGE/usr/share/APPLaunch/bin/cp0-imu"
