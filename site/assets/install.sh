#!/bin/sh
# Install the Invntr binary without requiring a Rust toolchain.
#   curl -fsSL https://invntr.dev/install.sh | sh
set -eu

REPO="yashodhanmohan/invntr"
INSTALL_DIR="${INVNTR_INSTALL_DIR:-$HOME/.local/bin}"

OS="$(uname -s)"
ARCH="$(uname -m)"
case "$OS:$ARCH" in
  Darwin:arm64|Darwin:aarch64) ASSET="invntr-macos-arm64.tar.gz" ;;
  Linux:x86_64|Linux:amd64)    ASSET="invntr-linux-x86_64.tar.gz" ;;
  *)
    echo "invntr install.sh: unsupported platform $OS/$ARCH (supported: macOS arm64, Linux x86_64)" >&2
    echo "Build from source instead: cargo build --release" >&2
    exit 1
    ;;
esac

TAG="${INVNTR_VERSION:-latest}"
if [ "$TAG" = "latest" ]; then
  BASE="https://github.com/$REPO/releases/latest/download"
else
  BASE="https://github.com/$REPO/releases/download/$TAG"
fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "Downloading $ASSET from $BASE ..."
curl -fsSL "$BASE/$ASSET" -o "$TMP/$ASSET"
curl -fsSL "$BASE/SHA256SUMS.txt" -o "$TMP/SHA256SUMS.txt"

EXPECTED="$(grep " $ASSET\$" "$TMP/SHA256SUMS.txt" | awk '{print $1}')"
if [ -z "$EXPECTED" ]; then
  echo "invntr install.sh: checksum entry missing for $ASSET" >&2
  exit 1
fi
if command -v sha256sum >/dev/null 2>&1; then
  ACTUAL="$(sha256sum "$TMP/$ASSET" | awk '{print $1}')"
else
  ACTUAL="$(shasum -a 256 "$TMP/$ASSET" | awk '{print $1}')"
fi
if [ "$EXPECTED" != "$ACTUAL" ]; then
  echo "invntr install.sh: SHA-256 mismatch (expected $EXPECTED, got $ACTUAL)" >&2
  exit 1
fi

mkdir -p "$INSTALL_DIR"
tar -C "$TMP" -xzf "$TMP/$ASSET" invntr
install -m 0755 "$TMP/invntr" "$INSTALL_DIR/invntr"

echo "Installed invntr to $INSTALL_DIR/invntr"
case ":$PATH:" in
  *":$INSTALL_DIR:"*) ;;
  *) echo "Add to PATH: export PATH=\"$INSTALL_DIR:\$PATH\"" ;;
esac
echo "Next: run 'invntr init' to create a zero-bloat lab and print MCP config for your AI agent."
