#!/usr/bin/env bash
# Layer 3: Deterministic native SwiftUI visual regression check across all 7 reference screens
# plus edge-case layouts (long names, constrained height).
#
# Usage:
#   ./tools/verify/gate/test_ui_visual.sh                   # Render and compare against pinned baselines
#   ./tools/verify/gate/test_ui_visual.sh --update-baselines # Update pinned baselines (explicit review required)
#   ./tools/verify/gate/test_ui_visual.sh --render-only <dir>
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
SRC="$ROOT/app/Sources/SoundZeroApp"
BASELINES="$ROOT/app/Tests/VisualSnapshots/baselines"
DIFF_DIR="$ROOT/build/ui-visual-diffs"

MODE="compare"
OUT_DIR=""
if [[ "${1:-}" == "--update-baselines" ]]; then
    MODE="update"
elif [[ "${1:-}" == "--render-only" ]]; then
    MODE="render-only"
    OUT_DIR="${2:?Usage: test_ui_visual.sh --render-only <dir>}"
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

if [[ ! -f "$ROOT/target/release/libsz_ffi.a" ]]; then
    cargo build --manifest-path "$ROOT/Cargo.toml" --release -p sz-ffi
fi

# Compile the exact shipping SwiftUI views (excluding @main SoundZeroApp.swift, AppIntents and Sparkle)
# together with VisualSnapshots/main.swift.
SWIFT_FILES=()
while IFS= read -r f; do
    base="$(basename "$f")"
    if [[ "$base" == "SoundZeroApp.swift" || "$base" == "ShortcutsIntents.swift" || "$base" == "AppUpdates.swift" ]]; then
        continue
    fi
    SWIFT_FILES+=("$f")
done < <(find "$SRC" -name "*.swift" | sort)

BIN="$WORK/SoundZeroVisualSnapshots"
swiftc -O \
    -parse-as-library \
    -I "$ROOT/app/Sources/CSoundZeroFFI" \
    -L "$ROOT/target/release" \
    -lsz_ffi -lc++ \
    -framework AppKit -framework AudioToolbox -framework CoreAudio \
    -framework CoreAudioKit -framework CoreFoundation -framework IOBluetooth -framework Security -framework CoreText \
    "${SWIFT_FILES[@]}" \
    "$ROOT/app/Tests/VisualSnapshots/main.swift" \
    -o "$BIN"

ACTUAL_DIR="${OUT_DIR:-$WORK/actual}"
mkdir -p "$ACTUAL_DIR"
"$BIN" "$ROOT" "$ACTUAL_DIR"

if [[ "$MODE" == "render-only" ]]; then
    echo "Rendered native visual captures to $ACTUAL_DIR"
    exit 0
fi

# Choose by environment, independently of the rendered dimensions or diff.
if [[ "$(cat "$ACTUAL_DIR/environment.txt")" == "macos15-2x" ]]; then
    BASELINES="$BASELINES-macos15-2x"
fi

if [[ "$MODE" == "update" ]]; then
    mkdir -p "$BASELINES"
    rm -f "$BASELINES"/*.png
    cp "$ACTUAL_DIR"/*.png "$BASELINES"/
    echo "Updated visual regression baselines in $BASELINES"
    exit 0
fi

# Compare actual renders against pinned native baselines without masking any control.
python3 - "$BASELINES" "$ACTUAL_DIR" "$DIFF_DIR" <<'PY'
import pathlib, sys
import struct, zlib

baselines_dir = pathlib.Path(sys.argv[1])
actual_dir = pathlib.Path(sys.argv[2])
diff_dir = pathlib.Path(sys.argv[3])

REQUIRED = [
    "rack",
    "matrix",
    "main",
    "speakers",
    "picker",
    "presets",
    "settings",
    "long-names",
    "constrained-height",
]

# Minimal pure-stdlib PNG reader + writer + per-pixel comparator (no Pillow needed).
def read_png_rgba(path: pathlib.Path):
    data = path.read_bytes()
    assert data[:8] == b"\x89PNG\r\n\x1a\n", f"Not PNG: {path}"
    pos = 8
    width = height = bit_depth = color_type = None
    idat = bytearray()
    while pos < len(data):
        length = struct.unpack(">I", data[pos:pos+4])[0]
        ctype = data[pos+4:pos+8]
        chunk = data[pos+8:pos+8+length]
        pos += 12 + length
        if ctype == b"IHDR":
            width, height, bit_depth, color_type, _, _, _ = struct.unpack(">IIBBBBB", chunk)
        elif ctype == b"IDAT":
            idat.extend(chunk)
        elif ctype == b"IEND":
            break
    assert bit_depth == 8 and color_type in (2, 6), f"Unsupported PNG format {bit_depth}/{color_type} in {path}"
    bpp = 4 if color_type == 6 else 3
    raw = zlib.decompress(bytes(idat))
    stride = width * bpp
    out = bytearray(width * height * 4)
    prev = bytearray(stride)
    idx = 0
    for y in range(height):
        ftype = raw[idx]
        idx += 1
        row = bytearray(raw[idx:idx+stride])
        idx += stride
        if ftype == 1:
            for i in range(bpp, stride):
                row[i] = (row[i] + row[i - bpp]) & 0xFF
        elif ftype == 2:
            for i in range(stride):
                row[i] = (row[i] + prev[i]) & 0xFF
        elif ftype == 3:
            for i in range(stride):
                a = row[i - bpp] if i >= bpp else 0
                b = prev[i]
                row[i] = (row[i] + ((a + b) >> 1)) & 0xFF
        elif ftype == 4:
            for i in range(stride):
                a = row[i - bpp] if i >= bpp else 0
                b = prev[i]
                c = prev[i - bpp] if i >= bpp else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pr = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                row[i] = (row[i] + pr) & 0xFF
        prev = row
        dst_row = y * width * 4
        if bpp == 4:
            out[dst_row:dst_row + width * 4] = row
        else:
            for x in range(width):
                out[dst_row + x*4:dst_row + x*4 + 3] = row[x*3:x*3 + 3]
                out[dst_row + x*4 + 3] = 255
    return width, height, bytes(out)

def write_png_rgba(path: pathlib.Path, width: int, height: int, rgba: bytes):
    def chunk(ctype: bytes, payload: bytes) -> bytes:
        return struct.pack(">I", len(payload)) + ctype + payload + struct.pack(">I", zlib.crc32(ctype + payload) & 0xFFFFFFFF)
    raw = bytearray()
    stride = width * 4
    for y in range(height):
        raw.append(0)
        raw.extend(rgba[y*stride:(y+1)*stride])
    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 6)) + chunk(b"IEND", b"")
    path.write_bytes(png)

failures = []
for name in REQUIRED:
    expected_path = baselines_dir / f"{name}.png"
    actual_path = actual_dir / f"{name}.png"
    if not expected_path.is_file():
        failures.append(f"{name}: missing baseline {expected_path} (run --update-baselines after review)")
        continue
    if not actual_path.is_file():
        failures.append(f"{name}: renderer did not emit {actual_path}")
        continue
    ew, eh, epix = read_png_rgba(expected_path)
    aw, ah, apix = read_png_rgba(actual_path)
    if (ew, eh) != (aw, ah):
        out_sub = diff_dir / name
        out_sub.mkdir(parents=True, exist_ok=True)
        (out_sub / "expected.png").write_bytes(expected_path.read_bytes())
        (out_sub / "actual.png").write_bytes(actual_path.read_bytes())
        failures.append(f"{name}: size mismatch expected {ew}x{eh} != actual {aw}x{ah} (saved to {out_sub})")
        continue
    total = ew * eh
    diff_pixels = 0
    max_channel_delta = 0
    diff_rgba = bytearray(len(epix))
    for i in range(0, len(epix), 4):
        dr = abs(epix[i] - apix[i])
        dg = abs(epix[i+1] - apix[i+1])
        db = abs(epix[i+2] - apix[i+2])
        da = abs(epix[i+3] - apix[i+3])
        d = max(dr, dg, db, da)
        if d > max_channel_delta:
            max_channel_delta = d
        if d > 2:
            diff_pixels += 1
            diff_rgba[i:i+4] = b"\xfc\x59\x50\xff"
        else:
            diff_rgba[i] = apix[i] // 3
            diff_rgba[i+1] = apix[i+1] // 3
            diff_rgba[i+2] = apix[i+2] // 3
            diff_rgba[i+3] = 255
    pct = (diff_pixels * 100.0) / max(total, 1)
    if diff_pixels > 0 and pct > 0.05:
        out_sub = diff_dir / name
        out_sub.mkdir(parents=True, exist_ok=True)
        (out_sub / "expected.png").write_bytes(expected_path.read_bytes())
        (out_sub / "actual.png").write_bytes(actual_path.read_bytes())
        write_png_rgba(out_sub / "diff.png", ew, eh, bytes(diff_rgba))
        failures.append(f"{name}: {diff_pixels}/{total} pixels ({pct:.3f}%, max delta {max_channel_delta}) differ (artifacts in {out_sub})")
    else:
        print(f"OK {name}: {ew}x{eh}, diff_pixels={diff_pixels} ({pct:.4f}%)")

if failures:
    print("VISUAL REGRESSION FAILED:", file=sys.stderr)
    for f in failures:
        print(f"  - {f}", file=sys.stderr)
    sys.exit(1)
print(f"Visual regression passed ({len(REQUIRED)} native screens matched baselines).")
PY
