//! Generate the trusted HyperPlonk catalog offline. Reuse Akita's exact
//! independent column profiles where available. Plan missing arities locally.
mod common;

use akita_config::{proof_optimized::fp128::Dense, CommitmentConfig, TrustedScheduleCatalog};
use akita_error::AkitaError;
use akita_params::{
    ChunkedWitnessCfg, GroupCommitPhaseParams, PolynomialGroupLayout, ScheduleLookupKey,
};
use akita_planner::{
    emit::{GroupedGenerationRequest, PrecommittedProducer, PreplannedSchedule},
    find_schedule, publish_artifact_outputs, render_schedule_artifact_outputs_with_validation,
    EmitSpec, MaterializationDiagnostics,
};
use hyperplonk_akita::CustomizedGates;
use std::path::Path;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let catalog = TrustedScheduleCatalog::<Dense>::from_artifact_bytes(
        &std::fs::read(root.join("../../artifacts/schedules/fp128_dense.aks"))?,
        ChunkedWitnessCfg::default_non_chunked(),
    )?;
    let mut arities = std::env::args()
        .skip(1)
        .map(|arg| arg.parse::<usize>())
        .collect::<Result<Vec<_>, _>>()?;
    let defaults = arities.is_empty();
    if defaults {
        arities = common::LOG_ROWS.to_vec();
    }
    arities.sort_unstable();
    arities.dedup();
    let mut spec = EmitSpec {
        family_name: Dense::schedule_family_name(),
        policy: *catalog.policy(),
        source_contract: Dense::committed_source_contract()?,
        keys: vec![],
        preplanned: vec![],
        grouped_requests: vec![],
        output_path: root.join("schedules/hyperplonk.aks"),
        ring_challenge_config: Dense::ring_challenge_config,
    };
    for n in arities {
        let layout = PolynomialGroupLayout::singleton(n);
        let key = ScheduleLookupKey::single(layout);
        let schedule = match catalog.resolve_key(&key) {
            Ok(row) => row.schedule().clone(),
            Err(AkitaError::UnsupportedSchedule(_)) => {
                eprintln!("Planning independent HyperPlonk column for {n} variables");
                find_schedule(
                    &key,
                    spec.source_contract,
                    &[],
                    &spec.policy,
                    spec.ring_challenge_config,
                )?
                .schedule
            }
            Err(error) => return Err(error.into()),
        };
        let profile = GroupCommitPhaseParams::try_from_params(layout, &schedule.root.params)?;
        spec.keys.push(layout);
        spec.preplanned.push(PreplannedSchedule {
            key,
            schedule,
            planner_cost: Default::default(),
        });
        let producer = PrecommittedProducer::from_config::<Dense>(profile)?;
        // The large benchmarks use only vanilla PLONK. Explicit arities
        // still request both gates, as in the original generator.
        let mut gates = vec![CustomizedGates::vanilla_plonk_gate()];
        if !defaults || n <= 19 {
            gates.push(CustomizedGates::jellyfish_turbo_plonk_gate());
        }
        for gate in gates {
            let prior = gate
                .num_opening_claims()?
                .checked_sub(1)
                .ok_or("empty batch")?;
            spec.grouped_requests
                .push(GroupedGenerationRequest::new(layout, vec![producer; prior]));
        }
    }

    let output = render_schedule_artifact_outputs_with_validation(
        &[spec],
        MaterializationDiagnostics {
            row_progress: true,
            planner_cost: false,
        },
        |spec, entries| {
            if entries.len() != spec.keys.len() + spec.grouped_requests.len() {
                return Err("planner could not produce all HyperPlonk rows".into());
            }
            Ok(())
        },
    )?;
    publish_artifact_outputs(output)?;
    Ok(())
}

#[test]
fn vanilla_catalog_covers_benchmark_sizes() -> Result<(), Box<dyn std::error::Error>> {
    let catalog = TrustedScheduleCatalog::<Dense>::from_artifact_bytes(
        include_bytes!("../schedules/hyperplonk.aks"),
        ChunkedWitnessCfg::default_non_chunked(),
    )?;
    let claims = CustomizedGates::vanilla_plonk_gate().num_opening_claims()?;
    for &n in common::LOG_ROWS {
        let column = PolynomialGroupLayout::singleton(n);
        let independent = catalog.resolve_key(&ScheduleLookupKey::single(column))?;
        catalog.resolve_key(&ScheduleLookupKey {
            root_accumulated_setup_prefix_len: 0,
            final_group: column,
            precommitteds: vec![independent.profiles().final_group; claims - 1],
        })?;
    }
    Ok(())
}
