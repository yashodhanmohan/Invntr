#!/bin/sh
# Builds all 20 pure-Rust science pack binaries in release mode and installs them into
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

# Mass Spectrometry (5)
install_bin bench-adduct-mass adduct_mass
install_bin bench-spectrum-clean spectrum_clean
install_bin bench-neutral-loss neutral_loss
install_bin bench-spectral-match spectral_match
install_bin bench-isotope-pattern isotope_pattern

# Structural Biology (5)
install_bin bench-pdb-parse pdb_parse
install_bin bench-plddt-analyze plddt_analyze
install_bin bench-kabsch-align kabsch_align
install_bin bench-contact-map contact_map
install_bin bench-ramachandran ramachandran

# Genomics & Sequence Science (5)
install_bin bench-seq-align seq_align
install_bin bench-protein-props protein_props
install_bin bench-motif-scan motif_scan
install_bin bench-variant-effect variant_effect
install_bin bench-orf-codon orf_codon

# Cheminformatics & Physical Chemistry (5)
install_bin bench-smiles-graph smiles_graph
install_bin bench-fingerprint-sim fingerprint_sim
install_bin bench-kinetics-fit kinetics_fit
install_bin bench-ph-speciation ph_speciation
install_bin bench-qsar-ridge qsar_ridge
