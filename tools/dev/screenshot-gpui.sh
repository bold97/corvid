#!/usr/bin/env bash
# Capture the GPUI shell in light and dark mode into docs/screenshots/.
#
# Needs xvfb-run, xwd (x11-apps), xdotool, and netpbm. On Ubuntu:
#   sudo apt-get install xvfb x11-apps xdotool netpbm
#
# A software Vulkan driver (mesa-vulkan-drivers, lavapipe) lets this run without a GPU. The
# window is captured by id so no desktop background appears in the image.
set -euo pipefail

cd "$(dirname "$0")/../.."

for tool in xvfb-run xwd xwdtopnm pnmtopng xdotool; do
  if ! command -v "$tool" >/dev/null; then
    echo "Missing $tool; install xvfb, x11-apps, xdotool, and netpbm." >&2
    exit 1
  fi
done

cargo build --manifest-path apps/corvid-gpui/Cargo.toml

capture() {
  local theme="$1" name="$2"
  local data="apps/corvid-gpui/target/screenshot-data-$theme"
  local xwd="target/gpui-$name.xwd"
  local pnm="target/gpui-$name.pnm"
  local vk=""
  if [ -f /usr/share/vulkan/icd.d/lvp_icd.json ]; then
    vk="VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json"
  fi

  echo "Capturing $name ($theme)..."
  rm -rf "$data"
  xvfb-run -a -s "-screen 0 1400x900x24" bash -c "
    $vk CORVID_DATA_DIR='$data' CORVID_THEME='$theme' \
      ./apps/corvid-gpui/target/debug/corvid-gpui >/tmp/corvid-gpui-$theme.log 2>&1 &
    app=\$!
    sleep 8
    wid=\$(xdotool search --class corvid | head -1)
    if [ -z \"\$wid\" ]; then
      echo 'GPUI window did not appear; see /tmp/corvid-gpui-$theme.log' >&2
      kill \$app 2>/dev/null || true
      exit 1
    fi
    xdotool windowmove \$wid 0 0
    sleep 1
    xwd -id \$wid > '$xwd'
    kill \$app 2>/dev/null || true
    wait \$app 2>/dev/null || true
  "
  xwdtopnm < "$xwd" > "$pnm"
  pnmtopng < "$pnm" > "docs/screenshots/$name.png"
  rm -f "$xwd" "$pnm"
  echo "Wrote docs/screenshots/$name.png"
}

capture light gpui-main-light
capture dark gpui-main-dark
