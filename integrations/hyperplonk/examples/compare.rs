//! One independent sample of Scribe's in-memory vanilla HyperPlonk workload.
//! The comparison runner generates a local testing SRS in a separate process.
#[path = "../../adjacent.rs"]
mod adjacent;
mod common;

use akita_pcs::AkitaSerialize;
use ark_bls12_381::{Bls12_381, Fr, G1Affine};
use ark_ff::PrimeField;
use ark_serialize::{CanonicalDeserialize, CanonicalSerialize};
use ark_std::UniformRand;
use hyperplonk::{
    prelude::{CustomizedGates, MockCircuit},
    HyperPlonkSNARK,
};
use hyperplonk_akita as akita;
use std::{
    error::Error,
    fs::File,
    io::{BufReader, BufWriter, Write},
    path::Path,
    time::{Duration, Instant},
};
use subroutines::{
    pcs::{
        prelude::{MultilinearKzgPCS, MultilinearUniversalParams},
        PolynomialCommitmentScheme,
    },
    IOPProof, PolyIOP,
};

type Kzg = MultilinearKzgPCS<Bls12_381>;
type Srs = MultilinearUniversalParams<Bls12_381>;

// Fixed-shape payload accounting. Count the field elements, omitting the
// vector length per message and the transcript-derived challenge point.
fn round_bytes<F: PrimeField>(proof: &IOPProof<F>) -> usize {
    let prefix = Vec::<F>::new().compressed_size();
    proof
        .proofs
        .iter()
        .map(|round| round.compressed_size() - prefix)
        .sum()
}

struct Sample {
    preprocess: Duration,
    prove: Duration,
    verify: Duration,
    claims: usize,
    payload: usize,
}

// Espresso pads the three-column permutation to the next power of two.
fn permutation<F: PrimeField>(rows: usize) -> Vec<F> {
    (0..4)
        .flat_map(|column| adjacent::permutation_column(rows, column))
        .map(F::from)
        .collect()
}

fn kzg_circuit(rows: usize, adjacent: bool) -> MockCircuit<Fr> {
    let gate = CustomizedGates::vanilla_plonk_gate();
    if !adjacent {
        return MockCircuit::new(rows, &gate);
    }
    // Espresso's column vectors are private. Fill them through its append API.
    let mut index = <PolyIOP<Fr> as HyperPlonkSNARK<Bls12_381, Kzg>>::Index::default();
    index.params.num_constraints = rows;
    index.params.num_pub_input = 4;
    index.params.gate_func = gate;
    index.selectors.resize(5, Default::default());
    let mut witnesses = vec![hyperplonk::prelude::WitnessColumn::default(); 3];
    let mut rng = ark_std::test_rng();
    for (w, q) in adjacent::rows(rows, || Fr::rand(&mut rng)) {
        for (column, value) in witnesses.iter_mut().zip(w) {
            column.append(value);
        }
        for (column, value) in index.selectors.iter_mut().zip(q) {
            column.append(value);
        }
    }
    index.permutation = permutation(rows);
    MockCircuit {
        public_inputs: witnesses[0].coeff_ref()[..4].to_vec(),
        witnesses,
        index,
    }
}

fn akita_circuit(rows: usize, adjacent: bool) -> akita::MockCircuit<akita::Scalar> {
    let gate = akita::CustomizedGates::vanilla_plonk_gate();
    if !adjacent {
        return akita::MockCircuit::new(rows, &gate);
    }
    let mut witnesses = vec![akita::WitnessColumn::default(); 3];
    let mut selectors = vec![akita::SelectorColumn::default(); 5];
    let mut rng = ark_std::test_rng();
    for (w, q) in adjacent::rows(rows, || akita::Scalar::rand(&mut rng)) {
        for (column, value) in witnesses.iter_mut().zip(w) {
            column.0.push(value);
        }
        for (column, value) in selectors.iter_mut().zip(q) {
            column.0.push(value);
        }
    }
    akita::MockCircuit {
        public_inputs: witnesses[0].0[..4].to_vec(),
        witnesses,
        index: akita::HyperPlonkIndex {
            params: akita::HyperPlonkParams {
                num_constraints: rows,
                num_pub_input: 4,
                gate_func: gate,
            },
            selectors,
            permutation: permutation(rows),
        },
    }
}

fn kzg(n: usize, rows: usize, path: &Path, adjacent: bool) -> Result<Sample, Box<dyn Error>> {
    // As in Scribe's hp-prover, only use a trusted, locally generated test SRS.
    let srs = Srs::deserialize_uncompressed_unchecked(BufReader::new(File::open(path)?))?;
    let circuit = kzg_circuit(rows, adjacent);
    let start = Instant::now();
    let (pk, vk) =
        <PolyIOP<Fr> as HyperPlonkSNARK<Bls12_381, Kzg>>::preprocess(&circuit.index, &srs)
            .map_err(|e| e.to_string())?;
    let preprocess = start.elapsed();
    let start = Instant::now();
    let proof = PolyIOP::prove(&pk, &circuit.public_inputs, &circuit.witnesses)
        .map_err(|e| e.to_string())?;
    let prove = start.elapsed();
    let start = Instant::now();
    let valid = PolyIOP::verify(&vk, &circuit.public_inputs, &proof).map_err(|e| e.to_string())?;
    let verify = start.elapsed();
    if !valid {
        return Err("KZG verification returned false".into());
    }
    let permutation = &proof.perm_check_proof;
    let claims = proof.batch_openings.f_i_eval_at_point_i.len();
    let commitments: usize = proof
        .witness_commits
        .iter()
        .chain([&permutation.frac_comm, &permutation.prod_x_comm])
        .map(CanonicalSerialize::compressed_size)
        .sum();
    // Espresso's private BatchProof contains a degree-two sumcheck (three
    // scalars per round) and one compressed quotient point per variable.
    let scalar = Fr::default().compressed_size();
    let opening = n * (3 * scalar + G1Affine::default().compressed_size());
    let payload = commitments
        + round_bytes(&proof.zero_check_proof)
        + round_bytes(&permutation.zero_check_proof)
        + claims * scalar
        + opening;
    Ok(Sample {
        preprocess,
        prove,
        verify,
        claims,
        payload,
    })
}

fn akita(rows: usize, adjacent: bool) -> Result<Sample, Box<dyn Error>> {
    let artifact =
        std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("schedules/hyperplonk.aks"))?;
    let circuit = akita_circuit(rows, adjacent);
    let start = Instant::now();
    let (pk, vk) = akita::preprocess(&circuit.index, &artifact)?;
    let preprocess = start.elapsed();
    let start = Instant::now();
    let proof = akita::prove(&pk, &circuit.public_inputs, &circuit.witnesses)?;
    let prove = start.elapsed();
    let start = Instant::now();
    akita::verify(&vk, &circuit.public_inputs, &proof)?;
    let verify = start.elapsed();
    let claims = proof.batch_openings.evaluations.len();
    let commitments: usize = proof
        .witness_commits
        .iter()
        .chain([&proof.frac_comm, &proof.prod_x_comm])
        .map(AkitaSerialize::compressed_size)
        .sum();
    let payload = commitments
        + round_bytes(&proof.zero_check_proof)
        + round_bytes(&proof.permutation_zero_check)
        + claims * akita::Scalar::default().compressed_size()
        + proof.batch_openings.proof.len();
    Ok(Sample {
        preprocess,
        prove,
        verify,
        claims,
        payload,
    })
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let mode = args.next().ok_or("expected setup, kzg or akita")?;
    let n: usize = args.next().ok_or("expected log2(rows)")?.parse()?;
    let rows = akita_error::checked::pow2(n).ok_or("invalid row count")?;
    if !common::LOG_ROWS.contains(&n) {
        return Err("unsupported comparison size".into());
    }
    let srs_path = match mode.as_str() {
        "setup" | "kzg" => Some(args.next().ok_or("expected local test SRS path")?),
        _ => None,
    };
    let wiring = args.next().unwrap_or_else(|| "identity".into());
    if !matches!(wiring.as_str(), "identity" | "adjacent") || args.next().is_some() {
        return Err("expected identity or adjacent wiring".into());
    }
    let adjacent = wiring == "adjacent";
    let sample = match mode.as_str() {
        "setup" => {
            let path = srs_path.ok_or("expected a new file for the test SRS")?;
            let srs =
                Kzg::gen_srs_for_testing(&mut ark_std::test_rng(), n).map_err(|e| e.to_string())?;
            let mut writer = BufWriter::new(File::create_new(path)?);
            srs.serialize_uncompressed(&mut writer)?;
            writer.flush()?;
            return Ok(());
        }
        "kzg" => kzg(
            n,
            rows,
            Path::new(&srs_path.ok_or("expected local test SRS")?),
            adjacent,
        )?,
        "akita" => akita(rows, adjacent)?,
        _ => return Err("expected setup, kzg or akita".into()),
    };
    if sample.claims != 22 {
        return Err("unexpected vanilla claim count".into());
    }
    println!(
        "{mode},{n},{},{},{},{},{},{},{wiring}",
        rayon::current_num_threads(),
        sample.claims,
        sample.preprocess.as_micros(),
        sample.prove.as_micros(),
        sample.verify.as_micros(),
        sample.payload
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn benchmark_modes_use_the_selected_wiring_in_both_fields() {
        let n = 16;
        for adjacent in [false, true] {
            let kzg = kzg_circuit(n, adjacent);
            let akita = akita_circuit(n, adjacent);
            assert!(kzg.is_satisfied() && akita.is_satisfied());
            let mut ids: Vec<_> = (0..4 * n as u64).collect();
            if adjacent {
                for i in 1..n {
                    ids.swap(i - 1, n + i);
                    assert_eq!(
                        kzg.witnesses[0].coeff_ref()[i - 1],
                        kzg.witnesses[1].coeff_ref()[i]
                    );
                    assert_eq!(akita.witnesses[0].0[i - 1], akita.witnesses[1].0[i]);
                }
            }
            assert!(kzg
                .index
                .permutation
                .into_iter()
                .eq(ids.iter().copied().map(Fr::from)));
            assert!(akita
                .index
                .permutation
                .into_iter()
                .eq(ids.into_iter().map(akita::Scalar::from)));
            assert_eq!(kzg.public_inputs, kzg.witnesses[0].coeff_ref()[..4]);
            assert_eq!(akita.public_inputs, akita.witnesses[0].0[..4]);
        }
    }
}
