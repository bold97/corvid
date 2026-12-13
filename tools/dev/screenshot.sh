#!/usr/bin/env bash
# Capture the demo window into docs/screenshots/main-100.png, or the composer with --compose.
#
# Needs xvfb-run, xwd (x11-apps), xwdtopnm/pnmtopng (netpbm), and python3. On Ubuntu:
#   sudo apt-get install xvfb x11-apps netpbm
#
# The single 100% DPI/dark capture is a preview; the release checklist calls for the full
# DPI/theme/locale matrix before a public release.
set -euo pipefail

COMPOSE=0
if [ "${1:-}" = "--compose" ]; then
  COMPOSE=1
elif [ $# -gt 0 ]; then
  echo "Usage: $0 [--compose]" >&2
  exit 2
fi
OUTPUT=docs/screenshots/main-100.png
if [ "$COMPOSE" = "1" ]; then
  OUTPUT=docs/screenshots/compose-100.png
fi

cd "$(dirname "$0")/../.."
for tool in xvfb-run xwd xwdtopnm pnmtopng python3; do
  if ! command -v "$tool" >/dev/null; then
    echo "Missing $tool; install xvfb, x11-apps, and netpbm." >&2
    exit 1
  fi
done

cargo build -p corvid-ui
rm -rf target/screenshot-data target/screenshot-fixtures
mkdir -p target/screenshot-fixtures docs/screenshots
cp tools/lab/fixtures/plain.eml tools/lab/fixtures/html.eml \
   tools/lab/fixtures/gbk.eml tools/lab/fixtures/attachment.eml \
   target/screenshot-fixtures/

xvfb-run -a -s "-screen 0 1280x800x24" bash -c "
  CORVID_DATA_DIR=target/screenshot-data \
  CORVID_DEMO_FIXTURES=target/screenshot-fixtures \
  CORVID_DEMO_COMPOSE=$COMPOSE \
  ./target/debug/corvid-ui --demo >/tmp/corvid-screenshot.log 2>&1 &
  app=\$!
  python3 -c 'import time; time.sleep(4)'
  xwd -root > target/screenshot.xwd
  kill \"\$app\" 2>/dev/null || true
  wait \"\$app\" 2>/dev/null || true
"

xwdtopnm < target/screenshot.xwd > target/screenshot.pnm
pnmtopng target/screenshot.pnm > "$OUTPUT"
rm -f target/screenshot.xwd target/screenshot.pnm
echo "Wrote $OUTPUT"
