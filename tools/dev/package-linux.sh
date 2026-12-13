#!/usr/bin/env bash
# Build a Linux x86_64 release archive with checksum.
#
#   tools/dev/package-linux.sh
#
# Produces dist/corvid-<version>-linux-x86_64.tar.gz and a .sha256 next to it. Signing is a
# release-time step (see docs/RELEASE.md); this archive is unsigned.
set -euo pipefail

cd "$(dirname "$0")/../.."

VERSION=$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import json,sys; print(json.load(sys.stdin)["packages"][0]["version"])')
NAME="corvid-${VERSION}-linux-x86_64"
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT

cargo build --release -p corvid-ui
mkdir -p dist
cp target/release/corvid-ui "$STAGE/"
cp README.md LICENSE ATTRIBUTION.md "$STAGE/"
tar -C "$STAGE" -czf "dist/${NAME}.tar.gz" .
( cd dist && sha256sum "${NAME}.tar.gz" | tee "${NAME}.tar.gz.sha256" )
echo "Wrote dist/${NAME}.tar.gz"
