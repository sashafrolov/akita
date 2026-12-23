#!/usr/bin/env bash
#SBATCH --job-name=hyperplonk
#SBATCH --partition=standard
#SBATCH --nodes=1
#SBATCH --ntasks=1
#SBATCH --cpus-per-task=64
#SBATCH --mem=256G
#SBATCH --time=06:00:00
#SBATCH --output=hp-%j.log

set -euo pipefail

# Slurm runs a spooled copy. Locate hp.sh relative to the submission directory.
cd "${SLURM_SUBMIT_DIR:?Submit with sbatch from bench_results or the repository root}"
if [[ -x bench_results/hp.sh ]]; then
  cd bench_results
fi

# Collect completed samples even if a prover fails, preserving its exit status.
status=0
./hp.sh run || status=$?
./hp.sh collect
exit "$status"
