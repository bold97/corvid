#!/usr/bin/env bash
# Install Linux build libraries on a GitHub Ubuntu runner.
#
# The runner image can include a Microsoft apt source that returns 403 for the current Ubuntu
# release, which makes `apt-get update` fail before any package is installed. Remove those
# sources, retry transient mirror failures, then install what the selected frontend needs:
#
#   tools/dev/apt-ci.sh          egui shell dependencies
#   tools/dev/apt-ci.sh --tauri  egui + Tauri/WebKitGTK dependencies
#   tools/dev/apt-ci.sh --gpui   egui + GPUI/X11 development dependencies
set -euo pipefail

TAURI=0
GPUI=0
if [ "${1:-}" = "--tauri" ]; then
  TAURI=1
elif [ "${1:-}" = "--gpui" ]; then
  GPUI=1
elif [ $# -gt 0 ]; then
  echo "Usage: $0 [--tauri|--gpui]" >&2
  exit 2
fi

sudo find /etc/apt/sources.list.d -maxdepth 1 -type f \
  \( -iname '*microsoft*' -o -iname '*azure*' \) -delete 2>/dev/null || true
echo 'Acquire::Retries "3"; Acquire::http::Timeout "30"; Acquire::https::Timeout "30";' \
  | sudo tee /etc/apt/apt.conf.d/80-corvid-ci >/dev/null
sudo apt-get update
sudo apt-get install -y libgtk-3-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev \
  libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libdbus-1-dev
if [ "$TAURI" = "1" ]; then
  sudo apt-get install -y libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev \
    libxdo-dev libssl-dev patchelf
fi
if [ "$GPUI" = "1" ]; then
  sudo apt-get install -y libfontconfig1-dev libfreetype-dev libxkbcommon-dev \
    libxkbcommon-x11-dev libxcb1-dev
fi
