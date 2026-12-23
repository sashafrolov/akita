# HyperPlonk benchmarks

Run these commands from `bench_results` on a compute node. The checkout
includes the Akita schedules for every size in the sweep. The build uses
the repository's pinned Rust toolchain and the two integration lockfiles.
Cargo needs access to the locked dependencies on the first build.

```bash
./hp.sh build
THREADS=8 LOG_ROWS=20 ./hp.sh run
./hp.sh run
./hp.sh collect
```

The default comparison runs **Akita Hyperplonk** (CPU fp128) and
**KZG Hyperplonk** (Espresso multilinear KZG over BLS12-381) in memory.
Each uses three witness columns, five selectors and the same
[adjacent-row copy rule](../integrations/adjacent.rs). The two fields use
different random values. Each process checks its proof and 22 evaluation
claims before reporting a sample.

The full sweep uses 8, 16, 32 and 64 Rayon workers and all powers from
2²⁰ through 2²⁶. Use an allocation with enough CPUs for the largest thread
count. A single invocation runs sequentially, with one sample per prover
per configuration and no warm-up. It skips completed samples, including
the small test above. A complete sweep produces 28 data rows in each of
`hp/akita.csv` and `hp/kzg.csv`.

## Choose a subset or repeat measurements

```bash
export OUT=hp-repeat
THREADS="8 16" LOG_ROWS="21 22" RUNS=3 ./hp.sh run
./hp.sh collect
```

`RUNS` is the desired total including earlier repetitions. Change `OUT` for
a fresh experiment, especially after switching machines or revisions.
Keep the same `OUT` for collection. Join CSVs by `run`, `threads` and
`log_rows`. Compare `prove_us` and `verify_us` in microseconds. The runner
uses separate processes and leaves circuit generation and KZG setup
outside those timers.

KZG generates a fresh deterministic test SRS once per pending size in
each invocation. It reuses the file for all thread counts and repetitions
at that size and deletes it before moving on. Allow about 12 GiB of
temporary disk at 2²⁶. The in-memory KZG prover may require over 170 GiB
of RAM at that size. Check memory use with smaller sizes first.

## Streaming Scribe

To compare Akita with the vendored Scribe read/write prover, use

```bash
THREADS=8 LOG_ROWS=20 ./hp.sh run scribe
./hp.sh collect
```

This mode uses [scribe-adjacent](../integrations/scribe/README.md) and
writes `scribe.csv` with separate setup, indexing and witness times. It
shares completed Akita samples within the same output directory. To run
all three provers, run both modes with the same settings before collecting.

Scratch selection uses `HP_SCRATCH`, `SLURM_TMPDIR`, `TMPDIR`, then `/tmp`.
For Scribe, choose a local SSD with space for the polynomial files. The
Linux implementation uses `O_DIRECT` and `fallocate`. Scribe generates
its test SRS in memory for each invocation.

## Slurm

Build once in the shared checkout. The examples use the manifest directory
recorded at build time to locate the schedule file. From `bench_results`,
submit the full in-memory sweep and CSV collection as one job.

```bash
sbatch hp.sbatch
```

The job requests one node, one task, 64 CPUs, 256 GiB and six hours on
`standard`. You can disconnect after Slurm returns the job ID. Output goes
to `hp-<jobid>.log` in the submission directory. If the job hits the time
limit, resubmit the same command to resume. Run `./hp.sh collect` manually
to collect partial results after a timeout.

### Alternative job arrays

To submit one task per thread count and circuit size, use the following
commands. Adjust memory, time, partition and account for your site.

```bash
for t in 8 16 32 64; do
  sbatch --nodes=1 --ntasks=1 --cpus-per-task="$t" --array=20-26%1 \
    --job-name="hp-$t" --time=04:00:00 --mem=200G \
    --wrap='THREADS="$SLURM_CPUS_PER_TASK" LOG_ROWS="$SLURM_ARRAY_TASK_ID" ./hp.sh run'
done
```

After all tasks finish, run `./hp.sh collect`. Each task writes separate
sample files. Avoid submitting duplicate jobs for the same configuration
and output directory.

## Schedule maintenance

Only run `./hp.sh schedules` after building if you want to regenerate the
[trusted catalog](../integrations/hyperplonk/README.md#trusted-schedules).
It replaces the tracked catalog and can take substantial CPU time. Changing
the number of threads or repetitions requires no regeneration.
