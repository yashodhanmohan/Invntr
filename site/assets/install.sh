#!/bin/sh
# Install the Invntr binary without requiring a Rust toolchain.
#   curl -fsSL https://invntr.dev/install.sh | sh
set -eu

REPO="yashodhanmohan/invntr"
INSTALL_DIR="${INVNTR_INSTALL_DIR:-$HOME/.local/bin}"

OS="$(uname -s)"
ARCH="$(uname -m)"
case "$OS:$ARCH" in
  Darwin:arm64|Darwin:aarch64)
    ASSET="invntr-macos-arm64.tar.gz"
    SHELF_ASSET="invntr-shelf-macos-arm64.tar.gz"
    ;;
  Linux:x86_64|Linux:amd64)
    ASSET="invntr-linux-x86_64.tar.gz"
    SHELF_ASSET="invntr-shelf-linux-x86_64.tar.gz"
    ;;
  *)
    echo "invntr install.sh: unsupported platform $OS/$ARCH (supported: macOS arm64, Linux x86_64)" >&2
    echo "Build from source instead: cargo build --release" >&2
    exit 1
    ;;
esac

INVNTR_HOME_DIR="${INVNTR_HOME:-$HOME/.invntr}"
WITH_SHELF=1
for arg in "$@"; do
  case "$arg" in
    --no-shelf) WITH_SHELF=0 ;;
    --shelf)    WITH_SHELF=1 ;;
  esac
done
if [ "${INVNTR_NO_SHELF:-0}" = "1" ]; then
  WITH_SHELF=0
fi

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

check_sha256() {
  _file=$1
  _asset=$2
  _expected="$(grep " $_asset\$" "$TMP/SHA256SUMS.txt" | awk '{print $1}')"
  if [ -z "$_expected" ]; then
    echo "invntr install.sh: checksum entry missing for $_asset" >&2
    exit 1
  fi
  if command -v sha256sum >/dev/null 2>&1; then
    _actual="$(sha256sum "$_file" | awk '{print $1}')"
  else
    _actual="$(shasum -a 256 "$_file" | awk '{print $1}')"
  fi
  if [ "$_expected" != "$_actual" ]; then
    echo "invntr install.sh: SHA-256 mismatch for $_asset (expected $_expected, got $_actual)" >&2
    exit 1
  fi
}

check_sha256 "$TMP/$ASSET" "$ASSET"

mkdir -p "$INSTALL_DIR"
tar -C "$TMP" -xzf "$TMP/$ASSET" invntr
install -m 0755 "$TMP/invntr" "$INSTALL_DIR/invntr"

VERSION="$("$INSTALL_DIR/invntr" --version 2>/dev/null || true)"
echo "Installed ${VERSION:-invntr} to $INSTALL_DIR/invntr"

if [ "$WITH_SHELF" = "1" ]; then
  if grep -q " $SHELF_ASSET\$" "$TMP/SHA256SUMS.txt"; then
    echo "Downloading prebuilt instrument shelf ($SHELF_ASSET) ..."
    curl -fsSL "$BASE/$SHELF_ASSET" -o "$TMP/$SHELF_ASSET"
    check_sha256 "$TMP/$SHELF_ASSET" "$SHELF_ASSET"
    SHELF_BASE="$INVNTR_HOME_DIR/shelf"
    SHELF_STAGE="$SHELF_BASE/.stage.$$"
    rm -rf "$SHELF_STAGE"
    mkdir -p "$SHELF_STAGE"
    tar -C "$SHELF_STAGE" -xzf "$TMP/$SHELF_ASSET"
    if [ -d "$SHELF_STAGE/instruments" ]; then
      rm -rf "$SHELF_BASE/instruments"
      mv "$SHELF_STAGE/instruments" "$SHELF_BASE/instruments"
      rmdir "$SHELF_STAGE" 2>/dev/null || rm -rf "$SHELF_STAGE"
      N_SHELF="$(find "$SHELF_BASE/instruments" -mindepth 1 -maxdepth 1 -type d | wc -l | tr -d ' ')"
      echo "Installed prebuilt instrument shelf ($N_SHELF instruments, no Rust needed to admit) to $SHELF_BASE/instruments"
    else
      rm -rf "$SHELF_STAGE"
      echo "Warning: $SHELF_ASSET did not contain an instruments/ folder; skipping shelf cache." >&2
    fi
  else
    echo "Note: $TAG release does not include prebuilt shelf tarball $SHELF_ASSET; source admission uses cargo."
  fi
fi

# This script runs in a child process, so it cannot change the PATH of the shell that started it. It says
# exactly what to type instead, for the shell that ran it (its parent process; else the login shell), and
# edits no file.
case ":$PATH:" in
  *":$INSTALL_DIR:"*)
    FOUND="$(command -v invntr 2>/dev/null || true)"
    if [ -n "$FOUND" ] && [ "$FOUND" != "$INSTALL_DIR/invntr" ]; then
      echo "Note: another invntr comes first on your PATH: $FOUND"
    fi
    ;;
  *)
    SHELL_NAME="$(ps -o comm= -p "$PPID" 2>/dev/null || true)"
    SHELL_NAME="${SHELL_NAME##*/}"
    SHELL_NAME="${SHELL_NAME#-}"
    case "$SHELL_NAME" in
      zsh|bash|fish|dash|ksh|mksh|sh) ;;
      *) SHELL_NAME="${SHELL##*/}" ;;
    esac
    echo
    echo "$INSTALL_DIR is not on your PATH yet."
    if [ "$SHELL_NAME" = "fish" ]; then
      echo "In this terminal and every new one (fish), run:"
      echo
      echo "  fish_add_path $INSTALL_DIR"
    else
      # The tilde stays as written: it is printed for the person to type, and their shell expands it.
      # shellcheck disable=SC2088
      case "$SHELL_NAME" in
        zsh) RC="~/.zshrc" ;;
        bash) if [ "$OS" = "Darwin" ]; then RC="~/.bash_profile"; else RC="~/.bashrc"; fi ;;
        dash|ksh|mksh|sh) RC="~/.profile" ;;
        *) RC="" ;;
      esac
      LINE="export PATH=\"$INSTALL_DIR:\$PATH\""
      echo "To use invntr in this terminal, run the line below (if you pasted a block from invntr.dev, its next line does this):"
      echo
      echo "  $LINE"
      echo
      if [ -n "$RC" ]; then
        echo "To keep it for new terminals, add that line to $RC (you are running $SHELL_NAME), for example:"
        echo
        echo "  echo '$LINE' >> $RC"
      else
        echo "To keep it for new terminals, add that line to your shell's start-up file."
      fi
    fi
    echo
    ;;
esac
echo "Next: in the folder for your lab, run 'invntr init' to create the lab and print the MCP config for your AI agent (the invntr.dev blocks do this too)."
