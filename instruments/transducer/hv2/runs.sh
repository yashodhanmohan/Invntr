#!/bin/zsh
# HV-2's candidate spring through transducer and dynamics (W7 named case).
# Run from bench/ with BENCH_LAB, BENCH_INSTRUMENTS and BENCH_BIN_DIR set; transducer and dynamics admitted.
# The 500 microstrain patch limit is an assumption of the agent (no source), stated in NOTES.md.
set -e
B=$BENCH_BIN_DIR/bench
S="HV-2 transducer (final)"
rid() { python3 -c "import json,sys;d=json.load(sys.stdin);print(d.get('run') or sys.exit('run failed: '+json.dumps(d)[:600]))"; }
STEEL=(beam_E_Pa=185e9 beam_thickness_m=0.0004 beam_width_m=0.01 beam_density_kg_per_m3=7900 length_m=0.042 tip_mass_kg=0.0167)
PZT1='patches=[{"name":"PZT","material":"PZT-5A","thickness_m":0.000127,"width_m":0.01,"length_m":0.01,"start_m":0,"face":"top"}]'
PZT2='patches=[{"name":"PZT","material":"PZT-5A","thickness_m":0.000127,"width_m":0.01,"length_m":0.01,"start_m":0,"face":"both"}]'
PVDF1='patches=[{"name":"PVDF","material":"PVDF","thickness_m":0.000052,"width_m":0.01,"length_m":0.01,"start_m":0,"face":"top"}]'
A1=$($B run transducer $STEEL "$PZT1" --study="$S" | rid); echo "A1 one PZT-5A patch, 42 mm, point mass at the end: $A1"
A2=$($B run transducer $STEEL tip_offset_m=0.005 "$PZT1" --study="$S" | rid); echo "A2 the same, mass centre 5 mm beyond the end: $A2"
A3=$($B run transducer $STEEL "$PZT2" --study="$S" | rid); echo "A3 two PZT-5A patches (both faces, parallel), 42 mm: $A3"
A4=$($B run transducer $STEEL "$PZT1" shape=static --study="$S" | rid); echo "A4 one patch, static tip-load shape: $A4"
D=(excitation=sine zeta_mech=0.01)
chain() { # $1 label, $2 patches, $3 extra transducer input
  T=$($B run transducer $STEEL "$2" tune_length_to_Hz=24.667 'tune_length_range_m=[0.03,0.08]' base_velocity_rms_mmps=2.8 --study="$S" | rid); echo "$1: tuned to 24.667 Hz: $T"
  F=("mass_kg=@${T}:dynamics.mass_kg" "stiffness_N_per_m=@${T}:dynamics.stiffness_N_per_m" "theta_N_per_V=@${T}:dynamics.theta_N_per_V" "capacitance_F=@${T}:dynamics.capacitance_F")
  D0=$($B run dynamics $F $D frequency_Hz=24.667 velocity_rms_mmps=2.8 load_ohm=best --study="$S" | rid); echo "$1: dynamics 24.667 Hz, best load: $D0"
  DL=$($B run dynamics $F $D frequency_Hz=24.371 velocity_rms_mmps=2.8 "load_ohm=@${D0}:best_load_ohm" --study="$S" | rid); echo "$1: dynamics 24.371 Hz: $DL"
  DH=$($B run dynamics $F $D frequency_Hz=24.963 velocity_rms_mmps=2.8 "load_ohm=@${D0}:best_load_ohm" --study="$S" | rid); echo "$1: dynamics 24.963 Hz: $DH"
  DF=$($B run dynamics $F $D frequency_Hz=24.667 "velocity_rms_mmps=@${T}:dynamics.velocity_rms_mmps" "load_ohm=@${D0}:best_load_ohm" --study="$S" | rid); echo "$1: dynamics 24.667 Hz, base vibration x forcing ratio: $DF"
  W=$($B run transducer $STEEL "$2" "length_m=@${T}:length_m" "swing_mm=@${D0}:swing_mm" $3 --study="$S" | rid); echo "$1: stress and strain at the 24.667 Hz swing: $W"
}
chain "PZT-5A one patch" "$PZT1" strain_limit=5e-4
TUNED=$T
chain "PZT-5A two patches" "$PZT2" strain_limit=5e-4
chain "PVDF one patch" "$PVDF1"
# Tolerances on the tuned one-patch design: thickness 0.40 mm sd 0.01, free length sd 0.1 mm about the
# tuned length, patch start 0 to 0.3 mm from the clamp (it cannot go under the clamp). +- read as one sd.
N=$($B run transducer $STEEL "$PZT1" "length_m=@${TUNED}:length_m" --study="$S" | rid); echo "nominal tuned one-patch design (length by reference): $N"
LN=$($B show $N | python3 -c "import json,sys;print(json.load(sys.stdin)['inputs']['length_m'])")
SW=$($B sweep transducer --base=@$N --normal=beam_thickness_m=0.0004:0.00001 --normal=length_m=$LN:0.0001 --uniform=patches.0.start_m=0:0.0003 --count=200 --seed=1 \
  --collect=sc_frequency_Hz --collect=oc_frequency_Hz --collect=coupling_k2 --collect=stress_per_mm_MPa --collect=stress_per_mm_bare_MPa \
  --within=sc_frequency_Hz=24.371:24.963 --jobs=6 --study="$S" | rid); echo "tolerance sweep: $SW"
# Which tolerance drives the spread: one at a time, 100 draws each.
for V in --normal=beam_thickness_m=0.0004:0.00001 --normal=length_m=$LN:0.0001 --uniform=patches.0.start_m=0:0.0003; do
  X=$($B sweep transducer --base=@$N $V --count=100 --seed=2 --collect=sc_frequency_Hz --within=sc_frequency_Hz=24.371:24.963 --jobs=6 --study="$S" | rid); echo "one at a time $V: $X"
done
