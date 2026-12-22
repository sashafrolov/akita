use akita_error::AkitaError;
use hyperplonk_akita::{
    preprocess, prove, verify, CustomizedGates, HyperPlonkIndex, HyperPlonkParams, MockCircuit,
    Scalar as F, SelectorColumn, WitnessColumn,
};

fn schedule() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/schedules/hyperplonk.aks"
    ))
    .unwrap()
}

#[test]
fn rejects_malformed_and_unsupported_indices() {
    let mut circuit = MockCircuit::<F>::new(16, &CustomizedGates::vanilla_plonk_gate());
    assert!(circuit.is_satisfied());
    let artifact = schedule();
    assert!(matches!(
        preprocess(&circuit.index, &artifact),
        Err(AkitaError::UnsupportedSchedule(_))
    ));
    circuit.index.permutation.clear();
    assert!(matches!(
        preprocess(&circuit.index, &artifact),
        Err(AkitaError::InvalidInput(_))
    ));
    // A single-column row exists at n=14, but the general Akita catalog
    // has no row for this circuit's complete batch.
    let singleton = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../artifacts/schedules/fp128_dense.aks"
    ))
    .unwrap();
    let circuit = MockCircuit::<F>::new(1 << 14, &CustomizedGates::vanilla_plonk_gate());
    assert!(matches!(
        preprocess(&circuit.index, &singleton),
        Err(AkitaError::UnsupportedSchedule(_))
    ));
}

#[test]
fn prove_and_verify_with_cross_column_copy_constraints() {
    // a[i] + b[i] = c[i] and a[i+1] = b[i], wrapping at the last row.
    // The latter gives a non-identity wiring permutation across all rows.
    let rows = 1 << 14;
    let zero = F::from(0u64);
    let one = F::from(1u64);
    let a: Vec<_> = (1..=rows as u64).map(F::from).collect();
    let mut b = a.clone();
    b.rotate_left(1);
    let c = a.iter().zip(&b).map(|(&x, &y)| x + y).collect();
    let public = a[..4].to_vec();
    let wires = [WitnessColumn(a), WitnessColumn(b), WitnessColumn(c)];
    let mut permutation = arithmetic::identity_permutation(14, 3);
    for i in 0..rows {
        permutation.swap((i + 1) % rows, rows + i);
    }
    let mut index = HyperPlonkIndex {
        params: HyperPlonkParams {
            num_constraints: rows,
            num_pub_input: public.len(),
            gate_func: CustomizedGates::vanilla_plonk_gate(),
        },
        permutation,
        selectors: [one, one, -one, zero, zero]
            .into_iter()
            .map(|q| SelectorColumn(vec![q; rows]))
            .collect(),
    };
    let (pk, vk) = preprocess(&index, &schedule()).unwrap();
    assert!(prove(&pk, &public, &wires[..2]).is_err());
    let mut changed = public.clone();
    changed[0] += one;
    assert!(prove(&pk, &changed, &wires).is_err());

    let proof = prove(&pk, &public, &wires).unwrap();
    drop(pk);
    index.permutation.swap(0, 1);
    let (_, other_vk) = preprocess(&index, &schedule()).unwrap();
    drop(index);
    drop(wires);
    assert_eq!(proof.batch_openings.evaluations.len(), 22);
    assert!(!proof.batch_openings.proof.is_empty());
    verify(&vk, &public, &proof).unwrap();
    assert!(verify(&other_vk, &public, &proof).is_err());
    assert!(verify(&vk, &changed, &proof).is_err());
    assert!(verify(&vk, &public[..2], &proof).is_err());

    let mut bad = proof.clone();
    bad.batch_openings.proof[0] ^= 1;
    assert!(verify(&vk, &public, &bad).is_err());
    let mut bad = proof.clone();
    bad.batch_openings.evaluations.swap(10, 11);
    assert!(verify(&vk, &public, &bad).is_err());
    let mut bad = proof.clone();
    // The product-root check still passes if only the left child changes.
    bad.batch_openings.evaluations[1] += one;
    assert!(verify(&vk, &public, &bad).is_err());
    let mut bad = proof.clone();
    bad.batch_openings.evaluations[3] += one;
    assert!(verify(&vk, &public, &bad).is_err());
    let mut bad = proof.clone();
    bad.batch_openings.proof.pop();
    assert!(verify(&vk, &public, &bad).is_err());
    let mut bad = proof.clone();
    bad.batch_openings.proof.push(0);
    assert!(verify(&vk, &public, &bad).is_err());
    let mut bad = proof.clone();
    bad.batch_openings.evaluations.pop();
    assert!(verify(&vk, &public, &bad).is_err());
    let mut bad = proof.clone();
    bad.batch_openings.evaluations.clear();
    assert!(verify(&vk, &public, &bad).is_err());
    let mut bad = proof.clone();
    bad.witness_commits.swap(0, 1);
    assert!(verify(&vk, &public, &bad).is_err());
    let mut bad = proof.clone();
    bad.zero_check_proof.proofs.clear();
    assert!(verify(&vk, &public, &bad).is_err());
    let mut bad = proof.clone();
    bad.zero_check_proof.proofs[0] = Default::default();
    assert!(verify(&vk, &public, &bad).is_err());
    let mut bad = proof;
    bad.permutation_zero_check.point[0] += one;
    assert!(verify(&vk, &public, &bad).is_err());
}

#[test]
fn espresso_turbo_gate_roundtrip() {
    let circuit = MockCircuit::<F>::new(1 << 14, &CustomizedGates::jellyfish_turbo_plonk_gate());
    assert!(circuit.is_satisfied());
    let (pk, vk) = preprocess(&circuit.index, &schedule()).unwrap();
    let proof = prove(&pk, &circuit.public_inputs, &circuit.witnesses).unwrap();
    assert_eq!(proof.batch_openings.evaluations.len(), 36);
    assert!(!proof.batch_openings.proof.is_empty());
    verify(&vk, &circuit.public_inputs, &proof).unwrap();
}
