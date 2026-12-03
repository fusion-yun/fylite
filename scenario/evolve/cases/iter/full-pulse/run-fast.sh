#!/usr/bin/env bash
# ITER 15 MA full pulse (PR26414 programme), Fast mode: 0-D heat and particles, spectral core + external free boundary.
# Usage: bash scenario/evolve/cases/iter/full-pulse/run-fast.sh <new-output-dir>   (from the repository root)
# The kernel library: $KERNEL, default target/release/libfylite_kernel_static.so (build: see README.md).
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../../../../.." && pwd)"
out="${1:?output directory (must not exist)}"
shift
kernel="${KERNEL:-$root/target/release/libfylite_kernel_static.so}"
cd "$root"
A2_SAVE_CORE_FIELDS=1 A2_FULL_PROFILES=1 python3 tools/eq_layer/a2_march.py \
  --kernel "$kernel" --step "$here/start-fast" --program "$here/waveform_iter15_start_fast.json" --out "$out" \
  --machine facts/iter-15ma --external --external-reg 1e-2 --external-max-move 0.5 --external-coil-limit \
  --axis-equilibrium-q --binding-tol 2e-5 --binding-passes 1500 --binding-relax 0.7 \
  --dpsi 1e-3 --harmonics 6 --radial 10 --radial-tail-tol 5e-3 --radial-max 20 --ip-tol 5e-4 --anderson 2 \
  --set state_axis_project=1 --set state_axis_cells=4 --cell-centred \
  --nbi-electron-fraction 0.75 --cd-centre 0.05 --cd-width 0.25 \
  --impurity-fraction Ne=1.4e-3 --impurity-fraction W=2.6e-5 --impurity-from 76 \
  --impurity-fraction-early Ne=1e-7 --impurity-fraction-early W=1e-9 --ash-tau-ratio 5 \
  --set sawtooth=1 --set saw_mix=1.2 --set saw_width=0.15 \
  --adaptive-dt --retry-min 0.125 --dt 20 --dt-ramp 1 --until 683 --snapshot-every 5 --animate-layout iter-fast "$@"
