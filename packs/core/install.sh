#!/bin/sh
# Builds all 20 ported pure-Rust core Bench instruments in release mode and installs them into
# instruments/<name>/bin/ (git-ignored). Uses an isolated target folder; zero Python.
set -eu

PACK=$(cd "$(dirname "$0")" && pwd)
BENCH=$(cd "$PACK/../.." && pwd)
TARGET="$PACK/target"

(cd "$PACK" && CARGO_TARGET_DIR="$TARGET" cargo build --release --bins)

install_bin() {
  bin_name=$1
  inst_name=$2
  dst_dir="$BENCH/instruments/$inst_name/bin"
  mkdir -p "$dst_dir"
  cp "$TARGET/release/$bin_name" "$dst_dir/$bin_name.tmp"
  chmod +x "$dst_dir/$bin_name.tmp"
  mv "$dst_dir/$bin_name.tmp" "$dst_dir/$bin_name"
  echo "installed $bin_name -> instruments/$inst_name/bin/$bin_name"
}

install_bin bench-acoustics acoustics
install_bin bench-arm arm
install_bin bench-beam beam
install_bin bench-buckled-beam buckled_beam
install_bin bench-cad-export cad_export
install_bin bench-channel2d channel2d
install_bin bench-circuit circuit
install_bin bench-compare compare
install_bin bench-drawing drawing
install_bin bench-dynamics dynamics
install_bin bench-elastica elastica
install_bin bench-fatigue fatigue
install_bin bench-fea3d fea3d
install_bin bench-fit fit
install_bin bench-gear-train gear_train
install_bin bench-material material
install_bin bench-measure measure
install_bin bench-molecule3d molecule3d
install_bin bench-optics optics
install_bin bench-plot plot
install_bin bench-resonator resonator
install_bin bench-servo-control servo_control
install_bin bench-solid solid
install_bin bench-strip strip
install_bin bench-surface-finish surface_finish
install_bin bench-trajectory trajectory
install_bin bench-transducer transducer
