// Copyright (c) 2023 Espresso Systems (espressosys.com)
// Adapted from hyperplonk/src/snark.rs and subroutines/src/poly_iop.
// See LICENSE-Espresso.

//! The same RAM-resident HyperPlonk IOP, specialized to Akita commitments.
use crate::{
    invalid,
    pcs::{Oracle, Pcs, PcsVerifier, Queries, Role},
    product, Commitment, HyperPlonkIndex, HyperPlonkParams, Openings, Result, Scalar as F,
    Transcript, WitnessColumn,
};
use akita_error::{checked, AkitaError};
use arithmetic::{evaluate_opt, gen_eval_point, VPAuxInfo, VirtualPolynomial};
use ark_ff::{One, Zero};
use ark_poly::DenseMultilinearExtension;
use ark_std::log2;
use rayon::prelude::*;
use std::sync::Arc;
use subroutines::{IOPProof, PolyIOP, ZeroCheck};

pub struct ProvingKey {
    params: HyperPlonkParams,
    pcs: Pcs,
    permutations: Vec<Oracle>,
    selectors: Vec<Oracle>,
}

pub struct VerifyingKey {
    params: HyperPlonkParams,
    pcs: PcsVerifier,
    permutations: Vec<Commitment>,
    selectors: Vec<Commitment>,
}

#[derive(Clone, Debug)]
pub struct HyperPlonkProof {
    pub witness_commits: Vec<Commitment>,
    pub zero_check_proof: IOPProof<F>,
    pub frac_comm: Commitment,
    pub prod_x_comm: Commitment,
    pub permutation_zero_check: IOPProof<F>,
    pub batch_openings: Openings,
}

/// Preprocess the trusted circuit index and a trusted fp128_dense schedule
/// artifact. Each column has its own commitment, including the index columns.
pub fn preprocess(
    index: &HyperPlonkIndex<F>,
    artifact: &[u8],
) -> Result<(ProvingKey, VerifyingKey)> {
    let params = &index.params;
    let rows = params.num_constraints;
    let width = params.num_witness_columns();
    let wires = checked::product([rows, width]).ok_or_else(|| invalid("wire count overflow"))?;
    if !rows.is_power_of_two()
        || rows < 2
        || !params.num_pub_input.is_power_of_two()
        || params.num_pub_input > rows
        || params.gate_func.gates.is_empty()
        || index.selectors.len() != params.num_selector_columns()
        || index.selectors.iter().any(|s| s.0.len() != rows)
        || index.permutation.len() < wires
    {
        return Err(invalid("invalid HyperPlonk index dimensions"));
    }
    let n = params.num_variables();
    let (pcs, verifier) = Pcs::setup(n, params.gate_func.num_opening_claims()?, artifact)?;
    let commit_column = |values: &[F], role| {
        pcs.commit(
            Arc::new(DenseMultilinearExtension::from_evaluations_slice(n, values)),
            role,
        )
    };
    // Espresso pads the permutation to a power of two columns. Only the
    // actual witness columns participate in the permutation argument.
    let permutations = index
        .permutation
        .chunks_exact(rows)
        .take(width)
        .enumerate()
        .map(|(i, values)| {
            // Each permutation column is queried once. Its profile is known
            // at preprocessing, so the first can occupy Akita's final slot.
            commit_column(
                values,
                if i == 0 {
                    Role::Final
                } else {
                    Role::Precommitted
                },
            )
        })
        .collect::<Result<Vec<_>>>()?;
    let selectors = index
        .selectors
        .par_iter()
        .map(|s| commit_column(&s.0, Role::Precommitted))
        .collect::<Result<Vec<_>>>()?;
    let vk = VerifyingKey {
        params: params.clone(),
        pcs: verifier,
        permutations: permutations.iter().map(public_commitment).collect(),
        selectors: selectors.iter().map(public_commitment).collect(),
    };
    Ok((
        ProvingKey {
            params: params.clone(),
            pcs,
            permutations,
            selectors,
        },
        vk,
    ))
}

fn public_commitment(oracle: &Oracle) -> Commitment {
    oracle.output.committed_group.clone()
}

fn witness_transcript(commitments: &[Commitment]) -> Result<Transcript> {
    let mut transcript = Transcript::new(b"hyperplonk");
    for commitment in commitments {
        transcript
            .append_message(b"w", commitment.digest().as_bytes())
            .map_err(invalid)?;
    }
    Ok(transcript)
}

fn permutation_challenges(transcript: &mut Transcript) -> Result<(F, F)> {
    let beta = transcript
        .get_and_append_challenge(b"beta")
        .map_err(invalid)?;
    let gamma = transcript
        .get_and_append_challenge(b"gamma")
        .map_err(invalid)?;
    Ok((beta, gamma))
}

fn product_challenge(
    transcript: &mut Transcript,
    frac: &Commitment,
    prod: &Commitment,
) -> Result<F> {
    transcript
        .append_message(b"frac(x)", frac.digest().as_bytes())
        .map_err(invalid)?;
    transcript
        .append_message(b"prod(x)", prod.digest().as_bytes())
        .map_err(invalid)?;
    transcript
        .get_and_append_challenge(b"alpha")
        .map_err(invalid)
}

/// All points use Espresso's little-endian ordering. The two children of
/// the product tree prepend a bit and drop the last challenge coordinate.
struct Points<'a> {
    perm: &'a [F],
    left: Vec<F>,
    right: Vec<F>,
    root: Vec<F>,
    gate: &'a [F],
    pi: Vec<F>,
}

impl<'a> Points<'a> {
    fn new(
        perm: &'a [F],
        gate: &'a [F],
        public_len: usize,
        transcript: &mut Transcript,
    ) -> Result<Self> {
        let (_, prefix) = perm.split_last().ok_or(AkitaError::InvalidProof)?;
        let mut pi = transcript
            .get_and_append_challenge_vectors(b"r_pi", log2(public_len) as usize)
            .map_err(invalid)?;
        pi.resize(perm.len(), F::zero());
        Ok(Self {
            perm,
            gate,
            pi,
            left: [&[F::zero()][..], prefix].concat(),
            right: [&[F::one()][..], prefix].concat(),
            root: [&[F::zero()][..], &vec![F::one(); prefix.len()]].concat(),
        })
    }

    // One order for both the prover's retained oracles and verifier's public commitments.
    fn queries<T>(
        &'a self,
        prod: &'a T,
        frac: &'a T,
        perms: &'a [T],
        witnesses: &'a [T],
        selectors: &'a [T],
    ) -> Result<Queries<'a, T>> {
        let mut queries = vec![
            (prod, self.perm),
            (prod, &self.left),
            (prod, &self.right),
            (prod, &self.root),
            (frac, self.perm),
            (frac, &self.left),
            (frac, &self.right),
        ];
        let final_index = queries.len(); // First permutation column.
        queries.extend(perms.iter().chain(witnesses).map(|p| (p, self.perm)));
        queries.extend(witnesses.iter().chain(selectors).map(|p| (p, self.gate)));
        queries.push((witnesses.first().ok_or(AkitaError::InvalidProof)?, &self.pi));
        Ok(Queries {
            entries: queries,
            final_index,
        })
    }
}

/// Prove the gate, copy constraints, and public input prefix.
pub fn prove(
    pk: &ProvingKey,
    public: &[F],
    witnesses: &[WitnessColumn<F>],
) -> Result<HyperPlonkProof> {
    let params = &pk.params;
    if public.len() != params.num_pub_input
        || witnesses.len() != params.num_witness_columns()
        || witnesses
            .iter()
            .any(|w| w.0.len() != params.num_constraints)
        || !witnesses.first().is_some_and(|w| w.0.starts_with(public))
    {
        return Err(invalid(
            "witness dimensions or public input prefix mismatch",
        ));
    }
    let n = params.num_variables();
    let wires = witnesses
        .par_iter()
        .map(|w| {
            pk.pcs.commit(
                Arc::new(DenseMultilinearExtension::from_evaluations_slice(n, &w.0)),
                Role::Precommitted,
            )
        })
        .collect::<Result<Vec<_>>>()?;
    let witness_commits: Vec<_> = wires.iter().map(public_commitment).collect();
    let mut transcript = witness_transcript(&witness_commits)?;

    let mut gate = VirtualPolynomial::new(n);
    for (coefficient, selector, indices) in &params.gate_func.gates {
        let factors = selector
            .iter()
            .map(|&i| pk.selectors[i].poly.clone())
            .chain(indices.iter().map(|&i| wires[i].poly.clone()));
        gate.add_mle_list(factors, F::from(*coefficient))
            .map_err(invalid)?;
    }
    let zero_check_proof =
        <PolyIOP<F> as ZeroCheck<F>>::prove(&gate, &mut transcript).map_err(invalid)?;

    let (beta, gamma) = permutation_challenges(&mut transcript)?;
    let witness_polys: Vec<_> = wires.iter().map(|w| w.poly.clone()).collect();
    let perms: Vec<_> = pk.permutations.iter().map(|p| p.poly.clone()).collect();
    let (nums, denoms) =
        product::compute_nums_and_denoms(&beta, &gamma, &witness_polys, &witness_polys, &perms)
            .map_err(invalid)?;
    let fraction = product::compute_frac_poly(&nums, &denoms).map_err(invalid)?;
    let product = product::compute_product_poly(&fraction).map_err(invalid)?;
    let frac = pk.pcs.commit(fraction, Role::Precommitted)?;
    let prod = pk.pcs.commit(product, Role::Precommitted)?;
    let alpha = product_challenge(
        &mut transcript,
        &frac.output.committed_group,
        &prod.output.committed_group,
    )?;
    let (permutation_zero_check, _) = product::prove_zero_check(
        &nums,
        &denoms,
        &frac.poly,
        &prod.poly,
        &alpha,
        &mut transcript,
    )
    .map_err(invalid)?;
    let points = Points::new(
        &permutation_zero_check.point,
        &zero_check_proof.point,
        public.len(),
        &mut transcript,
    )?;
    let queries = points.queries(&prod, &frac, &pk.permutations, &wires, &pk.selectors)?;
    let batch_openings = pk.pcs.multi_open(queries, &mut transcript)?;
    Ok(HyperPlonkProof {
        witness_commits,
        zero_check_proof,
        permutation_zero_check,
        prod_x_comm: prod.output.committed_group,
        frac_comm: frac.output.committed_group,
        batch_openings,
    })
}

/// Espresso indexes the first two evaluations and each round in its verifier.
/// Validate both dimensions before passing an in-memory proof into that code.
fn verify_zero(
    proof: &IOPProof<F>,
    n: usize,
    degree: usize,
    transcript: &mut Transcript,
) -> Result<(Vec<F>, F)> {
    use ark_serialize::CanonicalSerialize;
    // Each round includes an encoded vector length, then degree + 2 values
    // because ZeroCheck multiplies the relation by the equality polynomial.
    let width = checked::sum([degree, 2]).ok_or(AkitaError::InvalidProof)?;
    let bytes = checked::mul_add(width, F::zero().compressed_size(), 0u64.compressed_size())
        .ok_or(AkitaError::InvalidProof)?;
    if proof.proofs.len() != n
        || proof.point.len() != n
        || proof.proofs.iter().any(|m| m.compressed_size() != bytes)
    {
        return Err(AkitaError::InvalidProof);
    }
    let aux = VPAuxInfo {
        num_variables: n,
        max_degree: degree,
        phantom: std::marker::PhantomData,
    };
    let claim = <PolyIOP<F> as ZeroCheck<F>>::verify(proof, &aux, transcript)
        .map_err(|_| AkitaError::InvalidProof)?;
    if claim.point != proof.point {
        return Err(AkitaError::InvalidProof);
    }
    Ok((claim.point, claim.expected_evaluation))
}

/// Verify from the public key and statement alone. Malformed proofs return an error.
pub fn verify(vk: &VerifyingKey, public: &[F], proof: &HyperPlonkProof) -> Result<()> {
    let params = &vk.params;
    let width = params.num_witness_columns();
    let n = params.num_variables();
    if public.len() != params.num_pub_input || proof.witness_commits.len() != width {
        return Err(AkitaError::InvalidProof);
    }

    // Split only at trusted circuit widths. The last product query is the
    // root of the product tree, which the permutation argument fixes to one.
    let [prod, prod0, prod1, root, frac, frac0, frac1, rest @ ..] =
        proof.batch_openings.evaluations.as_slice()
    else {
        return Err(AkitaError::InvalidProof);
    };
    if *root != F::one() {
        return Err(AkitaError::InvalidProof);
    }
    let (perms, rest) = rest
        .split_at_checked(width)
        .ok_or(AkitaError::InvalidProof)?;
    let (w_perm, rest) = rest
        .split_at_checked(width)
        .ok_or(AkitaError::InvalidProof)?;
    let (w_gate, rest) = rest
        .split_at_checked(width)
        .ok_or(AkitaError::InvalidProof)?;
    let (pi_eval, selectors) = rest.split_last().ok_or(AkitaError::InvalidProof)?;
    if selectors.len() != params.num_selector_columns() {
        return Err(AkitaError::InvalidProof);
    }

    let mut transcript = witness_transcript(&proof.witness_commits)?;
    let (gate_point, expected_gate) = verify_zero(
        &proof.zero_check_proof,
        n,
        params.gate_func.degree(),
        &mut transcript,
    )?;
    let mut gate = F::zero();
    for (coefficient, selector, indices) in &params.gate_func.gates {
        let mut term = F::from(*coefficient);
        if let Some(i) = selector {
            term *= selectors.get(*i).ok_or(AkitaError::InvalidProof)?;
        }
        for &i in indices {
            term *= w_gate.get(i).ok_or(AkitaError::InvalidProof)?;
        }
        gate += term;
    }
    if gate != expected_gate {
        return Err(AkitaError::InvalidProof);
    }

    let (beta, gamma) = permutation_challenges(&mut transcript)?;
    let alpha = product_challenge(&mut transcript, &proof.frac_comm, &proof.prod_x_comm)?;
    let degree = checked::sum([width, 1]).ok_or(AkitaError::InvalidProof)?;
    let (perm_point, expected_perm) =
        verify_zero(&proof.permutation_zero_check, n, degree, &mut transcript)?;
    let last = *perm_point.last().ok_or(AkitaError::InvalidProof)?;
    let p1 = *frac0 + last * (*prod0 - frac0);
    let p2 = *frac1 + last * (*prod1 - frac1);
    let mut numerator = F::one();
    let mut denominator = F::one();
    for (i, (&w, &p)) in w_perm.iter().zip(perms).enumerate() {
        let id = params.eval_id_oracle(&gen_eval_point(i, log2(width) as usize, &perm_point))?;
        numerator *= w + beta * id + gamma;
        denominator *= w + beta * p + gamma;
    }
    if *prod - p1 * p2 + alpha * (*frac * denominator - numerator) != expected_perm {
        return Err(AkitaError::InvalidProof);
    }

    let points = Points::new(&perm_point, &gate_point, public.len(), &mut transcript)?;
    let ell = log2(public.len()) as usize;
    let public_poly = DenseMultilinearExtension::from_evaluations_slice(ell, public);
    if evaluate_opt(
        &public_poly,
        points.pi.get(..ell).ok_or(AkitaError::InvalidProof)?,
    ) != *pi_eval
    {
        return Err(AkitaError::InvalidProof);
    }
    let queries = points.queries(
        &proof.prod_x_comm,
        &proof.frac_comm,
        &vk.permutations,
        &proof.witness_commits,
        &vk.selectors,
    )?;
    vk.pcs
        .verify(&proof.batch_openings, queries, &mut transcript)
}
