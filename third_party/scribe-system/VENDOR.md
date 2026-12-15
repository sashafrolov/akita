# Scribe in Akita

This directory contains the Rust workspace from [Pratyush/scribe-system at bd12162](https://github.com/Pratyush/scribe-system/tree/bd1216220428fe7a6a1b9bf13c43ab977ccbd8c9).
It is a source snapshot licensed under MIT OR Apache-2.0. Both license files are included.
The snapshot omits Git metadata, editor and CI settings, machine-specific Cargo flags, mobile files, deployment scripts and contributor instructions.

The package named `scribe` lives in `scribe-snark/`. Keep the workspace root and sibling crates together because the manifests inherit dependencies and use relative paths.
Run `cargo test --manifest-path third_party/scribe-system/Cargo.toml` from the Akita root to test Scribe separately.
