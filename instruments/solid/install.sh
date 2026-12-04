#!/bin/sh
# Fetches the pinned SolidCraft CLI into bin/ (git-ignored). Run once after a checkout:
#   sh instruments/solid/install.sh
# SolidCraft (github.com/tangency-labs/solidcraft), MIT OR Apache-2.0; its geometry kernel is
# solidcore, a Rust port of SMLib / SM_API from NVIDIA's USD BRep (Apache-2.0).
# Release v0.45.0, asset solidcraft-cli-0.45.0-macos-universal.zip. The universal binary is cut to
# its arm64 slice (lipo -thin; the same bytes every time) to halve what the admission gate hashes.
set -eu
VERSION=0.45.0
ZIP_SHA256=485db24e83a610d41feb001f40fe40bb05cccf6b7bcc4220bb41f9979be96f02
BIN_SHA256=b63e8b78100fc6edee787493989cac59c65ed166ad0c9f7ba1c9022e218324cc
URL="https://github.com/tangency-labs/solidcraft/releases/download/v${VERSION}/solidcraft-cli-${VERSION}-macos-universal.zip"

here=$(cd "$(dirname "$0")" && pwd)
bin="$here/bin"
if [ -x "$bin/solidcraft-cli" ] && [ "$(shasum -a 256 "$bin/solidcraft-cli" | cut -d' ' -f1)" = "$BIN_SHA256" ]; then
  echo "solidcraft-cli $VERSION already installed"; exit 0
fi
[ "$(uname -s)" = Darwin ] && [ "$(uname -m)" = arm64 ] || { echo "install.sh knows macOS arm64 only; see NOTES.md for other hosts" >&2; exit 1; }
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fsSL -o "$tmp/cli.zip" "$URL"
got=$(shasum -a 256 "$tmp/cli.zip" | cut -d' ' -f1)
[ "$got" = "$ZIP_SHA256" ] || { echo "checksum mismatch: $got" >&2; exit 1; }
unzip -q "$tmp/cli.zip" -d "$tmp/x"
mkdir -p "$bin"
lipo -thin arm64 "$tmp/x/solidcraft-cli-${VERSION}-macos-universal/solidcraft-cli" -output "$bin/solidcraft-cli"
cp "$tmp/x/solidcraft-cli-${VERSION}-macos-universal/LICENSE-MIT" "$tmp/x/solidcraft-cli-${VERSION}-macos-universal/LICENSE-APACHE" "$tmp/x/solidcraft-cli-${VERSION}-macos-universal/NOTICE" "$bin/"
xattr -d com.apple.quarantine "$bin/solidcraft-cli" 2>/dev/null || true
chmod +x "$bin/solidcraft-cli"
got=$(shasum -a 256 "$bin/solidcraft-cli" | cut -d' ' -f1)
[ "$got" = "$BIN_SHA256" ] || { echo "arm64 slice checksum mismatch: $got" >&2; exit 1; }
echo "installed solidcraft-cli $VERSION (arm64) in $bin"
