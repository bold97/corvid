#!/usr/bin/env bash
# Package the GPUI native shell for Linux as a release tarball.
#
# The release workflow builds the Windows zip and macOS .app zip on their own runners; this script
# is for a local Linux smoke build and a reproducible archive. The binary is dynamically linked
# against the system GTK/fontconfig/X11 or Wayland stack; see apps/corvid-gpui/README.md.
set -euo pipefail

cd "$(dirname "$0")/../.."

if [ "$(uname -s)" != "Linux" ]; then
  echo "This script packages the Linux GPUI build only." >&2
  exit 2
fi

version=$(python3 -c \
  "import json; print(json.load(open('apps/corvid-tauri/tauri.conf.json'))['version'])")
gpui_version=$(sed -n 's/^version = "\(.*\)"/\1/p' apps/corvid-gpui/Cargo.toml | head -1)
if [ "$version" != "$gpui_version" ]; then
  echo "Version mismatch: tauri.conf.json $version, GPUI Cargo.toml $gpui_version." >&2
  exit 1
fi
arch=$(uname -m)

cargo build --release --manifest-path apps/corvid-gpui/Cargo.toml --locked

rm -rf dist/gpui-staging
mkdir -p dist/gpui-staging
cp apps/corvid-gpui/target/release/corvid-gpui dist/gpui-staging/
cp LICENSE dist/gpui-staging/
cp apps/corvid-gpui/README.md dist/gpui-staging/README.md

archive="dist/Corvid-${version}-gpui-linux-${arch}.tar.gz"
tar -czf "$archive" -C dist/gpui-staging .
(cd dist && sha256sum "$(basename "$archive")" > "$(basename "$archive").sha256")
rm -rf dist/gpui-staging
echo "Wrote $archive and $archive.sha256"
