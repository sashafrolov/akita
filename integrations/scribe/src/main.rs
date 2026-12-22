//! Scribe's original PST13 prover with a replayable adjacent-row workload.
#[path = "../../adjacent.rs"]
mod adjacent;

use ark_bls12_381::{Bls12_381, Fr};
use ark_std::{
    rand::{rngs::StdRng, SeedableRng},
    UniformRand,
};
use mle::{u48, SmallMLE, MLE};
use scribe::{
    pc::{pst13::PST13, PCScheme},
    snark::{
        custom_gate::CustomizedGates,
        structs::{Index, ScribeConfig},
        Scribe,
    },
};
use scribe_streams::{file_vec::FileVec, iterator::BatchedIterator, BUFFER_SIZE};
use std::time::Instant;

type Pcs = PST13<Bls12_381>;
type Prover = Scribe<Bls12_381, Pcs>;

// Replay the same rows for the index and witness. The iterator lives across
// batch boundaries, so B[BUFFER_SIZE] copies A[BUFFER_SIZE - 1] as well.
fn columns<const C: usize>(
    nv: usize,
    select: impl Fn([Fr; 3], [Fr; 5]) -> [Fr; C],
) -> Vec<MLE<Fr>> {
    let n = 1usize << nv;
    let mut rng = StdRng::seed_from_u64(0);
    let mut rows = adjacent::rows(n, || Fr::rand(&mut rng));
    let mut files: [FileVec<Fr>; C] = std::array::from_fn(|_| {
        if n <= BUFFER_SIZE {
            FileVec::new_buffer(Vec::with_capacity(n))
        } else {
            FileVec::new()
        }
    });
    let mut buffers: [Vec<Fr>; C] = std::array::from_fn(|_| Vec::with_capacity(n.min(BUFFER_SIZE)));
    for _ in (0..n).step_by(BUFFER_SIZE) {
        for (w, q) in rows.by_ref().take(BUFFER_SIZE) {
            for (buf, value) in buffers.iter_mut().zip(select(w, q)) {
                buf.push(value);
            }
        }
        for (file, buf) in files.iter_mut().zip(&mut buffers) {
            file.push_batch(buf);
            buf.clear();
        }
    }
    files
        .into_iter()
        .map(|file| MLE::from_evals(file, nv))
        .collect()
}

fn index(nv: usize) -> Index<Fr> {
    let n = 1usize << nv;
    let permutation = (0..3)
        .map(|column| {
            let ids = adjacent::permutation_column(n, column)
                .map(|id| u48::try_from(id).expect("wire ID fits the benchmark size limit"));
            SmallMLE::from_evals(FileVec::from_iter(ids), nv)
        })
        .collect();
    Index {
        config: ScribeConfig {
            num_constraints: n,
            num_pub_input: 4,
            gate_func: CustomizedGates::vanilla_plonk_gate(),
        },
        selectors: columns(nv, |_, q| q),
        permutation,
    }
}

fn run(nv: usize) -> Result<(), String> {
    let start = Instant::now();
    let srs = Pcs::gen_srs_for_testing(&mut StdRng::seed_from_u64(1), nv)
        .map_err(|e| format!("test SRS generation failed: {e:?}"))?;
    let setup = start.elapsed();
    let start = Instant::now();
    let (pk, vk) =
        Prover::preprocess(&index(nv), &srs).map_err(|e| format!("preprocessing failed: {e:?}"))?;
    let preprocessing = start.elapsed();
    drop(srs);
    let start = Instant::now();
    let witnesses = columns(nv, |w, _| w);
    let public = witnesses[0].evals().iter().take(4).to_vec();
    let synthesis = start.elapsed();
    let start = Instant::now();
    let proof =
        Prover::prove(&pk, &public, &witnesses).map_err(|e| format!("proving failed: {e:?}"))?;
    let prove = start.elapsed();
    let start = Instant::now();
    let valid =
        Prover::verify(&vk, &public, &proof).map_err(|e| format!("verification failed: {e:?}"))?;
    let verify = start.elapsed();
    let claims = proof.batch_openings.f_i_eval_at_point_i.len();
    if !valid || claims != 22 {
        return Err(format!(
            "invalid Scribe result (verified={valid}, claims={claims})"
        ));
    }
    println!(
        "adjacent,{nv},{claims},{},{},{},{},{}",
        setup.as_micros(),
        preprocessing.as_micros(),
        synthesis.as_micros(),
        prove.as_micros(),
        verify.as_micros()
    );
    Ok(())
}

fn main() -> Result<(), String> {
    let sizes: Vec<_> = std::env::args().skip(1).collect();
    if sizes.is_empty() {
        return Err("supply one or more log2 row counts, e.g. 21 22".into());
    }
    println!(
        "wiring,log_rows,claims,setup_us,index_and_preprocess_us,witness_us,prove_us,verify_us"
    );
    for size in sizes {
        let nv = size
            .parse()
            .ok()
            .filter(|n| (10..=28).contains(n))
            .ok_or_else(|| format!("expected a log2 row count in 10..=28, got {size}"))?;
        run(nv)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use scribe::snark::mock::MockCircuit;

    #[test]
    fn replay_satisfies_gates_and_copies_across_files() {
        let nv = BUFFER_SIZE.ilog2() as usize + 1;
        let witnesses = columns(nv, |w, _| w);
        let index = index(nv);
        assert!(witnesses.iter().all(|p| p.evals().is_file()));
        let a = witnesses[0].evals().iter().to_vec();
        let b = witnesses[1].evals().iter().to_vec();
        assert_eq!(&a[..a.len() - 1], &b[1..]);
        for (col, p) in index.permutation.iter().enumerate() {
            assert!(p.evals.is_file());
            let expected = adjacent::permutation_column(a.len(), col).map(Fr::from);
            assert!(p.evals_iter().to_vec().into_iter().eq(expected));
        }
        let circuit = MockCircuit {
            index,
            witnesses,
            public_inputs: a[..4].to_vec(),
        };
        assert!(circuit.is_satisfied());
    }

    #[test]
    fn scribe_round_trip() {
        run(10).unwrap();
    }
}
