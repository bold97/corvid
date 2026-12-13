#!/usr/bin/env bash
# Capture demo screenshots into docs/screenshots/.
#
#   tools/dev/screenshot.sh                     # main, 100%, dark
#   tools/dev/screenshot.sh --compose           # composer, 100%, dark
#   tools/dev/screenshot.sh --theme light       # main, 100%, light
#   tools/dev/screenshot.sh --scale 1.5         # main, 150%, dark
#   tools/dev/screenshot.sh --matrix            # 100/125/150/200% x light/dark + 100% compose
#
# Needs xvfb-run, xwd (x11-apps), xwdtopnm/pnmtopng (netpbm), and python3. On Ubuntu:
#   sudo apt-get install xvfb x11-apps netpbm
set -euo pipefail

usage() {
  echo "Usage: $0 [--compose] [--theme light|dark] [--scale 1|1.25|1.5|2] [--matrix]" >&2
}

COMPOSE=0
THEME=dark
SCALE=1
MATRIX=0
while [ $# -gt 0 ]; do
  case "$1" in
    --compose) COMPOSE=1 ;;
    --theme) THEME="${2:?--theme needs light or dark}"; shift ;;
    --scale) SCALE="${2:?--scale needs a number}"; shift ;;
    --matrix) MATRIX=1 ;;
    -h|--help) usage; exit 0 ;;
    *) usage; exit 2 ;;
  esac
  shift
done
case "$THEME" in light|dark) ;; *) echo "Theme must be light or dark." >&2; exit 2 ;; esac
case "$SCALE" in 1|1.25|1.5|2) ;; *) echo "Scale must be 1, 1.25, 1.5, or 2." >&2; exit 2 ;; esac

cd "$(dirname "$0")/../.."
for tool in xvfb-run xwd xwdtopnm pnmtopng python3; do
  if ! command -v "$tool" >/dev/null; then
    echo "Missing $tool; install xvfb, x11-apps, and netpbm." >&2
    exit 1
  fi
done

scale_label() {
  case "$1" in
    1) echo 100 ;;
    1.25) echo 125 ;;
    1.5) echo 150 ;;
    2) echo 200 ;;
  esac
}

capture() {
  local compose="$1" theme="$2" scale="$3" label="$4"
  local width height dpi name output xwd pnm
  width=$(python3 -c "print(int(1280 * $scale))")
  height=$(python3 -c "print(int(800 * $scale))")
  dpi=$(python3 -c "print(int(96 * $scale))")
  name="main-${label}-${theme}"
  if [ "$compose" = "1" ]; then
    name="compose-${label}-${theme}"
  fi
  output="docs/screenshots/${name}.png"
  xwd="target/screenshot-${label}-${theme}-${compose}.xwd"
  pnm="target/screenshot-${label}-${theme}-${compose}.pnm"

  echo "Capturing $name (${width}x${height}, dpi $dpi)..."
  # Fresh demo data per capture: every shot seeds the same four fixtures and the status bar is
  # identical.
  rm -rf target/screenshot-data
  xvfb-run -a -s "-screen 0 ${width}x${height}x24 -dpi ${dpi}" bash -c "
    WINIT_X11_SCALE_FACTOR=$scale \
    CORVID_NO_PERSIST=1 \
    CORVID_THEME=$theme \
    CORVID_DATA_DIR=target/screenshot-data \
    CORVID_DEMO_FIXTURES=target/screenshot-fixtures \
    CORVID_DEMO_COMPOSE=$compose \
    ./target/debug/corvid-ui --demo >/tmp/corvid-screenshot-${name}.log 2>&1 &
    app=\$!
    python3 -c 'import time; time.sleep(4)'
    xwd -root > '$xwd'
    kill \"\$app\" 2>/dev/null || true
    wait \"\$app\" 2>/dev/null || true
  "
  xwdtopnm < "$xwd" > "$pnm"
  pnmtopng "$pnm" > "$output"
  rm -f "$xwd" "$pnm"
  echo "Wrote $output"
}

cargo build -p corvid-ui
rm -rf target/screenshot-data target/screenshot-fixtures
mkdir -p target/screenshot-fixtures docs/screenshots
cp tools/lab/fixtures/plain.eml tools/lab/fixtures/html.eml \
   tools/lab/fixtures/gbk.eml tools/lab/fixtures/attachment.eml \
   target/screenshot-fixtures/

if [ "$MATRIX" = "1" ]; then
  for scale in 1 1.25 1.5 2; do
    label=$(scale_label "$scale")
    for theme in light dark; do
      capture 0 "$theme" "$scale" "$label"
    done
  done
  # The composer is enough at 100% for both themes.
  capture 1 light 1 100
  capture 1 dark 1 100
else
  capture "$COMPOSE" "$THEME" "$SCALE" "$(scale_label "$SCALE")"
fi
