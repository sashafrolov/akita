#!/usr/bin/env bash
# Run from bench_results or pass the path to this script from any directory.
set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
root=$(dirname -- "$here")
out=${OUT:-"$here/hp"}
compare="$root/target/release/examples/compare"
scribe="$root/target/release/scribe-adjacent"

case "${1:-}" in
  build)
    cd "$root"
    cargo build --locked --release --target-dir target \
      --manifest-path integrations/hyperplonk/Cargo.toml --example compare --example schedules
    cargo build --locked --release --target-dir target \
      --manifest-path integrations/scribe/Cargo.toml --bin scribe-adjacent
    ;;
  schedules)
    # Optional regeneration. The default sweep uses the checked-in catalog.
    cd "$root"
    exec target/release/examples/schedules
    ;;
  run)
    baseline=${2:-kzg}
    case "$baseline" in
      kzg|scribe) ;;
      *) echo 'Use ./hp.sh run [kzg|scribe]' >&2; exit 2 ;;
    esac
    if [[ ! -x "$compare" || ( $baseline == scribe && ! -x "$scribe" ) ]]; then
      echo 'Run ./hp.sh build first.' >&2
      exit 1
    fi
    runs=${RUNS:-1}
    [[ $runs =~ ^[1-9][0-9]*$ ]] || { echo 'RUNS must be positive' >&2; exit 2; }
    read -ra threads <<< "${THREADS:-8 16 32 64}"
    read -ra sizes <<< "${LOG_ROWS:-20 21 22 23 24 25 26}"
    for t in "${threads[@]}"; do
      [[ $t =~ ^[1-9][0-9]*$ ]] || { echo "Invalid thread count $t" >&2; exit 2; }
    done
    for n in "${sizes[@]}"; do
      [[ $n =~ ^[0-9]+$ ]] || { echo "Invalid log_rows $n" >&2; exit 2; }
    done
    scratch=${HP_SCRATCH:-${SLURM_TMPDIR:-${TMPDIR:-/tmp}}}
    tmp=$(mktemp -d "$scratch/hyperplonk.XXXXXXXX")
    trap 'rm -rf -- "$tmp"' EXIT
    export TMPDIR="$tmp" DETERMINISTIC_TEST_RNG=1
    mkdir -p "$out"
    for n in "${sizes[@]}"; do
      # One fresh local test SRS per size, shared across threads and repetitions.
      srs="$tmp/test-$n.srs"
      for t in "${threads[@]}"; do
        export RAYON_NUM_THREADS="$t"
        for ((r=1; r<=runs; r++)); do
          for prover in akita "$baseline"; do
            file="$out/t$t-n$n-r$r.$prover"
            [[ ! -s "$file" ]] || continue
            case "$prover" in
              akita) label="Akita Hyperplonk" ;;
              kzg) label="KZG Hyperplonk" ;;
              scribe) label="Scribe (streaming)" ;;
            esac
            echo "$label threads=$t log_rows=$n run=$r"
            if [[ $prover == scribe ]]; then
              row=$("$scribe" "$n" | tail -n 1)
              [[ $row == "adjacent,$n,22,"* ]] || { echo "Unexpected $label output $row" >&2; exit 1; }
              row="$t,$row"
            else
              if [[ $prover == kzg ]]; then
                if [[ ! -f $srs ]]; then
                  "$compare" setup "$n" "$srs"
                fi
                row=$("$compare" kzg "$n" "$srs" adjacent)
              else
                row=$("$compare" akita "$n" adjacent)
              fi
              [[ $row == "$prover,$n,$t,22,"*",adjacent" ]] || { echo "Unexpected $label output $row" >&2; exit 1; }
            fi
            printf '%s,%s\n' "$r" "$row" > "$file.tmp"
            mv "$file.tmp" "$file"
          done
        done
      done
      rm -f -- "$srs"
    done
    ;;
  collect)
    shopt -s nullglob
    for prover in akita kzg scribe; do
      samples=("$out"/t*-n*-r*."$prover")
      (( ${#samples[@]} )) || continue
      if [[ $prover == scribe ]]; then
        header=run,threads,wiring,log_rows,claims,setup_us,index_and_preprocess_us,witness_us,prove_us,verify_us
      else
        header=run,pcs,log_rows,threads,claims,preprocess_us,prove_us,verify_us,estimated_proof_bytes,wiring
      fi
      { echo "$header"; cat "${samples[@]}"; } > "$out/$prover.csv"
      echo "$out/$prover.csv (rows=${#samples[@]})"
    done
    ;;
  *)
    echo 'Usage: ./hp.sh build | schedules | run [kzg|scribe] | collect' >&2
    exit 2
    ;;
esac
