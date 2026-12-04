#!/bin/sh
# Fetches the pinned Gmsh 4.14.0 standalone binary into bin/ (git-ignored). Run once after a checkout:
#   sh instruments/fea3d/install.sh
# Gmsh (gmsh.info), release 4.14.0, official macOS arm64 DMG (gmsh-4.14.0-MacOSARM.dmg).
# Licence: GNU GPL v2+.
set -eu
VERSION=4.14.0
DMG_SHA256=e329c6def63a5e5c95bc062d2da8b9d3c3d7ba5abaeff31e38fe2f40d5ef337a
URL="https://gmsh.info/bin/MacOSX/gmsh-${VERSION}-MacOSARM.dmg"

here=$(cd "$(dirname "$0")" && pwd)
bin="$here/bin"
if [ -x "$bin/gmsh" ] && "$bin/gmsh" -version 2>/dev/null | grep -q "^${VERSION}$"; then
  echo "gmsh $VERSION already installed"; exit 0
fi
[ "$(uname -s)" = Darwin ] && [ "$(uname -m)" = arm64 ] || { echo "install.sh knows macOS arm64 only; see NOTES.md for other hosts" >&2; exit 1; }
tmp=$(mktemp -d)
cleanup() {
  hdiutil detach "$tmp/mnt" >/dev/null 2>&1 || true
  rm -rf "$tmp"
}
trap cleanup EXIT
curl -fsSL -o "$tmp/gmsh.dmg" "$URL"
got=$(shasum -a 256 "$tmp/gmsh.dmg" | cut -d' ' -f1)
[ "$got" = "$DMG_SHA256" ] || { echo "checksum mismatch: $got" >&2; exit 1; }
yes | PAGER=cat hdiutil attach -nobrowse -readonly -mountpoint "$tmp/mnt" "$tmp/gmsh.dmg" >/dev/null
mkdir -p "$bin"
cp "$tmp/mnt/Gmsh.app/Contents/MacOS/gmsh" "$bin/gmsh"
hdiutil detach "$tmp/mnt" >/dev/null
xattr -d com.apple.quarantine "$bin/gmsh" 2>/dev/null || true
chmod +x "$bin/gmsh"
codesign --force --sign - "$bin/gmsh" >/dev/null 2>&1 || true
"$bin/gmsh" -version
echo "installed gmsh $VERSION (arm64) in $bin"
