//! In-memory analogue of Scribe's hp-prover example.
use hyperplonk_akita::{preprocess, prove, verify, CustomizedGates, MockCircuit, Scalar};
use std::{path::Path, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let log_rows: usize = std::env::args().nth(1).as_deref().unwrap_or("14").parse()?;
    let rows = akita_error::checked::pow2(log_rows).ok_or("invalid row count")?;
    let schedule =
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("schedules/hyperplonk.aks"))?;
    let circuit = MockCircuit::<Scalar>::new(rows, &CustomizedGates::vanilla_plonk_gate());
    let (pk, vk) = preprocess(&circuit.index, &schedule)?;
    let start = Instant::now();
    let proof = prove(&pk, &circuit.public_inputs, &circuit.witnesses)?;
    println!(
        "HyperPlonk/Akita: Proving for {log_rows} took: {} us",
        start.elapsed().as_micros()
    );
    let start = Instant::now();
    verify(&vk, &circuit.public_inputs, &proof)?;
    println!(
        "Verified {} claims in one {}-byte Akita proof in {} us",
        proof.batch_openings.evaluations.len(),
        proof.batch_openings.proof.len(),
        start.elapsed().as_micros()
    );
    Ok(())
}
