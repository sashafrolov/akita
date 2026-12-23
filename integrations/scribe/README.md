# Adjacent-row copies in Scribe

Use [`./hp.sh run scribe`](../../bench_results/README.md#streaming-scribe)
from `bench_results` to compare this streaming prover against Akita.

This standalone experiment uses the [vendored Scribe snapshot](../../third_party/scribe-system/VENDOR.md)
at upstream revision `bd1216220428fe7a6a1b9bf13c43ab977ccbd8c9`. The Akita
repository records that tree in commit `00437f97072c57b77e8def55127676ae3823f8c2`.
Keep this crate, its lockfile, the [shared generator](../adjacent.rs), and
the vendor tree together. The snapshot retains its original identity-wired
benchmark. No changes to Scribe's prover, verifier, or workspace are needed.

Run from the Akita repository root on macOS or Linux. A small check at 2¹⁸
rows exercises disk-backed columns. Pass several log₂ row counts to run
the larger workloads in sequence.

```sh
cargo test --locked --release --manifest-path integrations/scribe/Cargo.toml --target-dir target
cargo build --locked --release --manifest-path integrations/scribe/Cargo.toml --target-dir target
RAYON_NUM_THREADS=8 target/release/scribe-adjacent 18
RAYON_NUM_THREADS=8 target/release/scribe-adjacent 21 22 > scribe-adjacent.csv
```

The generator draws the vanilla PLONK gate coefficients and witnesses,
sets B[i+1] to A[i], and solves for the constant selector. The index and
witness passes both start from seed 0. Each pass keeps the previous A and
a fixed set of buffers. Cross-row copies continue across file batches.
The index streams each permutation column in order using the same formula
as the [in-memory comparison](../hyperplonk/README.md). Scribe uses three
columns. Espresso's fourth permutation column is padding.

This runs the original Scribe PST13 commitment scheme over BLS12-381 with
arkworks 0.5. It generates a fresh, deterministic **test-only** SRS so
verification can be checked. The SRS generator itself uses memory that
grows with the circuit. The witness and proving stages use Scribe's
`FileVec` storage, which buffers small columns and uses temporary files
for larger ones. Set `TMPDIR` to choose a disk with enough free space.

Each size produces one CSV row after verification and a check for 22 claims.
The columns measure SRS generation, indexing with preprocessing, witness
synthesis, proving, and verification separately in microseconds. This is a
separate experiment from the in-memory KZG versus Akita comparison. The
two use different versions of arkworks, RNG seeds and storage paths.

## Keeping this version

Version the experiment and its lockfile next to the vendor tree in Git.
The lockfile pins registry dependencies. The Git revision pins local
dependencies, including Scribe itself. To keep a portable source archive
before refreshing Scribe, run the following from the repository root.

```sh
mkdir -p target
git ls-files -z third_party/scribe-system rust-toolchain.toml > target/scribe-files
printf '%s\0' integrations/adjacent.rs integrations/scribe/{Cargo.toml,Cargo.lock,README.md,src/main.rs} >> target/scribe-files
tar -czf target/scribe-adjacent-bd12162.tar.gz --null -T target/scribe-files
```

Extract into an empty directory and use the build commands above from
that directory. This archive includes the Scribe source and its licenses.
It needs Rust and access to the locked registry packages, either from a
Cargo cache or over the network. Keep a copy outside `target/` before
running `cargo clean`.
