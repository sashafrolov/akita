# Espresso HyperPlonk with Akita

This standalone crate runs Espresso's in-memory HyperPlonk prover and verifier
with Akita's CPU backend. It accepts a trusted HyperPlonk index and a trusted
Akita schedule artifact. It needs neither a pairing SRS nor temporary files.

## Run the vanilla PLONK example

From the Akita repository root, run

```sh
cargo run --locked --release --manifest-path integrations/hyperplonk/Cargo.toml --example vanilla -- 14
cargo test --locked --release --manifest-path integrations/hyperplonk/Cargo.toml
```

The argument is the base-two logarithm of the row count (14, 16, or 19 through 26).
The example uses the same mock circuit generator as the Espresso baseline
in Scribe. The proving timer excludes circuit generation, setup,
preprocessing, and verification.
The tests also exercise cross-column copy constraints and Espresso’s higher-degree
TurboPLONK gate.

## Compare with Espresso KZG

For a resumable cluster sweep with adjacent-row wiring, see the
[benchmark runner](../../bench_results/README.md). The Python runner below
also records process memory and runs a warm-up before measuring.

From the repository root on macOS or Linux, run

```sh
cargo build --release --locked --manifest-path integrations/hyperplonk/Cargo.toml --target-dir target --example compare
python3 integrations/hyperplonk/benchmarks/compare.py target/release/examples/compare > comparison.csv
```

The runner defaults to `--log-rows 14 16 19 --threads 8 --runs 5`. To run
the two larger, more memory-intensive cases separately, use

```sh
python3 integrations/hyperplonk/benchmarks/compare.py target/release/examples/compare --wiring adjacent --log-rows 21 22 > large-adjacent.csv
```

Choose `--wiring identity` (the default) to reproduce the original Espresso
mock workload. Choose `--wiring adjacent` for N−1 cross-column copy constraints.
The [shared generator](../adjacent.rs) carries A[i] into B[i+1], keeps
B[0] independent and computes the final selector after the copy. The
permutation swaps those pairs and fixes the remaining cells. This prevents
the permutation argument's numerator and denominator from being identical
on every row. Both modes use three witnesses, five selectors and four
public inputs. Both in-memory provers still materialize the full columns.
The [standalone Scribe experiment](../scribe/README.md) uses the same
adjacent-row rule with disk-backed streams.

For each size the runner generates a temporary KZG test SRS, warms up both
implementations once, then alternates the order of the measured pairs. Each sample runs in
a fresh process. The example emits a row only after verification succeeds
and the vanilla proof has 22 evaluation claims.

Both paths use the same release binary, Rust's default allocator, and the
vanilla circuit shape from Scribe's `bench-utils/src/hp.rs`. Espresso uses
BLS12-381 scalars and the Akita adapter uses fp128. The generators use
deterministic test randomness in their respective fields. These measurements
compare both complete implementations, including their field arithmetic.

- `preprocess_us` measures key preparation. Akita derives transparent setup
  here. KZG has already loaded a locally generated test SRS sized for the
  circuit. Circuit generation and file reads are outside the timers.
- `prove_us` and `verify_us` time the corresponding HyperPlonk calls.
- `peak_rss_bytes` covers the full child process, including the circuit,
  keys, and any loaded parameters. Separate setup processes are excluded.
  RSS counts resident pages and can understate memory demand during paging.
- `wiring` records the mode emitted by the binary. On macOS, `swapins_bytes`
  and `swapouts_bytes` report system-wide changes in swap page counts around
  that child, converted to bytes. They include other processes. On Linux
  these two fields are empty.
- `estimated_proof_bytes` counts five prover commitments, the two zero-check
  message sequences, 22 field evaluations, and the batch opening. Akita
  contributes its actual argument bytes and self-describing commitments.
  Espresso keeps its batch proof fields private, so the estimate counts
  three scalars and one compressed G1 point per variable. It omits
  transcript-derived points and outer vector framing. Neither integration
  defines a complete wire encoding.

### Adjacent-row wiring on Apple M3

[Raw results](benchmarks/apple-m3-adjacent.csv) from the in-memory
comparison on an Apple M3 with 16 GiB RAM, macOS 27.0.1, Rust 1.99.1 and
eight Rayon threads. All 20 measured proofs verified with 22 claims.
The table reports medians of five runs after one warm-up per configuration.
Proving excludes setup, preprocessing, witness generation and verification.

| Rows | PCS | Preprocess (s) | Prove (s) | Prove range (s) | Verify (ms) | Estimated proof bytes | System swap-outs (GiB) |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 2,097,152 | KZG | 20.55 | 32.13 | 28.55–39.33 | 7.72 | 11,360 | 1.79 |
| 2,097,152 | Akita | 0.56 | 4.09 | 3.77–4.30 | 23.19 | 82,992 | 0.00 |
| 4,194,304 | KZG | 66.38 | 108.91 | 98.52–129.53 | 16.01 | 11,856 | 20.03 |
| 4,194,304 | Akita | 0.97 | 14.18 | 8.85–18.96 | 23.76 | 83,324 | 1.09 |

The ratio of median proving times (KZG divided by Akita) was **7.86×**
at 2²¹ and **7.68×** at 2²². KZG verified faster and produced smaller
estimated proof payloads. At 2²² both processes encountered substantial
memory pressure. Swap counters span each entire child process and can
include repeated evictions of the same page. The identity measurements
below came from a different session with different paging activity.
Use the two sets of results as machine-specific measurements. Isolating
the cost of changing the wiring requires a controlled run with enough RAM
for both provers.

### Identity wiring on Apple M3

These are the medians of [five measured runs per configuration](benchmarks/apple-m3.csv)
on an Apple M3 with 16 GiB RAM, macOS 27.0.1, Rust 1.99.1, and eight Rayon
threads. The two largest sizes were measured in a second session using
the same release binary. All 50 measured proofs verified. Times are in
milliseconds.

| Rows | PCS | Preprocess | Prove | Verify | Peak RSS (MiB) | Estimated proof bytes |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 16,384 | KZG | 212.55 | 254.39 | 6.41 | 69.5 | 7,888 |
| 16,384 | Akita | 24.64 | 409.03 | 8.52 | 344.3 | 78,239 |
| 65,536 | KZG | 716.43 | 818.14 | 6.88 | 321.9 | 8,880 |
| 65,536 | Akita | 33.47 | 525.53 | 9.19 | 387.8 | 79,171 |
| 524,288 | KZG | 4920.99 | 5622.86 | 7.89 | 1453.1 | 10,368 |
| 524,288 | Akita | 94.96 | 1282.61 | 12.66 | 1342.9 | 81,197 |
| 2,097,152 | KZG | 17689.22 | 21896.87 | 6.54 | 4457.3 | 11,360 |
| 2,097,152 | Akita | 518.04 | 3440.50 | 22.10 | 3828.8 | 83,046 |
| 4,194,304 | KZG | 41921.29 | 67357.58 | 7.46 | 4750.5 | 11,856 |
| 4,194,304 | Akita | 441.12 | 7357.77 | 19.76 | 5204.7 | 83,352 |

Akita's proving speedup over KZG reached 4.38× at 2¹⁹ rows, 6.36× at 2²¹,
and 9.15× at 2²². At the largest size, proving times ranged from 5.76 to
7.44 seconds for Akita and 58.78 to 71.37 seconds for KZG. KZG verified
faster at all five sizes and produced smaller estimated proof payloads.
These results cover an in-memory mock circuit with identity wiring.

Memory pressure affected the comparison. The [paging samples](benchmarks/apple-m3-paging.csv)
record the changes in macOS system-wide `vm_stat` swap counters across
each measured process at 2²¹ and 2²², multiplied by the 16 KiB page size.
At 2²², the median volume of pages swapped out was 13.65 GiB during KZG
runs and zero during Akita runs. Those totals include other processes and
can count a page more than once. Unique memory usage and physical disk
traffic cannot be inferred from them. Repeat on a higher-memory host
to isolate scaling without paging.

## Integration boundary

- `preprocess(&index, artifact)` derives Akita's transparent setup and commits
  to the permutation and selector polynomials. The proving key retains their
  dense MLEs and private CPU handles. The verifying key has public commitments
  and the Akita verifier.
- `prove(&pk, &public_inputs, &witnesses)` commits to witness columns, runs
  the custom gate zero check and permutation product check, and opens all
  requested evaluations. Public inputs are the power-of-two prefix of the
  first witness column.
- `verify(&vk, &public_inputs, &proof)` replays Merlin, checks both subclaims,
  the product root and the public inputs, and verifies one Akita proof.
  Success is `Ok(())`. The proof is an in-memory Rust value.

The scalar field is Akita's `fp128::Field` with modulus
`2^128 - 1_780_711_455`. Espresso uses the arkworks 0.4 representation of
this prime. The adapter checks the modulus and converts canonical values at
the PCS boundary. Both sides fold adjacent rows first.

Espresso's KZG interface requires a pairing engine and curve commitments.
This port replaces that interface with `src/pcs.rs`. Merlin absorbs Akita
commitment digests under Espresso's labels. The ordered evaluation points and
values enter Merlin before the adapter derives the session for Akita.
Akita binds the full batch in its default Keccak transcript.

## How the batch works

Vanilla PLONK commits to 13 distinct polynomials. HyperPlonk still needs
22 scalar values to check its subclaims. The adapter submits them together
in one call to `batched_prove` and one call to `batched_verify`.

| Opening point | Polynomials | Values |
| --- | --- | ---: |
| Permutation challenge | Product, fraction, 3 permutation columns, 3 witnesses | 8 |
| Gate challenge | 3 witnesses and 5 selectors | 8 |
| Left child | Product and fraction | 2 |
| Right child | Product and fraction | 2 |
| Product root | Product | 1 |
| Public input challenge | First witness | 1 |

Akita associates each claim group with one point. Each column retains its own
commitment. When a column appears at several points, the prover reuses its
handle once per point. The groups share one recursive proof, with separate
work for each group in the root fold. This uses Akita's native support for
different points and skips Espresso's KZG-specific batching sumcheck and
linear combination of commitments. The two HyperPlonk zero checks are unchanged.

Akita's final group can require a different commitment profile. The first
permutation column is opened only once, so preprocessing can commit it with
that profile. After binding the evaluations in Espresso order, both sides
move that claim to the end for Akita. The verifier gets the schedule from
the trusted circuit setup. The proof contains no choice of schedule or order.

## Trusted schedules

`schedules/hyperplonk.aks` supplies an independent column row and a grouped
row for 22 vanilla claims at each supported arity. It also includes grouped
rows for 36 TurboPLONK claims at arities 14, 16, and 19.
Setup counts claims, including repeated columns. A missing grouped row
returns an error during preprocessing.

To rebuild this local catalog offline, run

```sh
cargo run --locked --release --manifest-path integrations/hyperplonk/Cargo.toml --example schedules
```

The default arities are 14, 16, and 19 through 26. Passing a list such as
`-- 14 16` replaces the catalog with both gate types at just those
arities. The generator reuses Akita's
independent column schedules when available and plans missing ones locally
before planning the grouped roots. Schedule generation runs separately from
proving. This crate keeps all columns in RAM and leaves the Scribe snapshot,
Akita protocol, and shared catalog unchanged.

## Source

Based on [EspressoSystems/hyperplonk at 2a3b55c](https://github.com/EspressoSystems/hyperplonk/tree/2a3b55c97ad8a5d6627108a2e7def2aeccb7f3b9).
Cargo pins Espresso's arithmetic, polynomial IOP subroutines (including sumcheck
and zero check), and transcript. The circuit, custom gate, product helpers,
and SNARK orchestration adapt the corresponding Espresso sources whose
interfaces are private or pairing-specific. See [LICENSE-Espresso](LICENSE-Espresso).
This integration is an experimental CPU baseline and has not been audited.
