//! The adapter owns Akita's private handles for as long as HyperPlonk may
//! query a polynomial. Only public commitments cross the verifier boundary.
use crate::{
    field::{integer, to_akita},
    invalid, Mle, Result, Scalar, Transcript,
};
use akita_config::proof_optimized::fp128::{Dense, Field};
use akita_error::AkitaError;
use akita_params::{
    ChunkedWitnessCfg, GroupCommitPhaseParams, OpeningScheduleSelection, PolynomialGroupLayout,
    ScheduleLookupKey,
};
use akita_pcs::{
    AkitaCommitmentScheme, AkitaProverSetup, AkitaVerifier, BasisMode, CommitOutput, CpuBackend,
    DensePoly, GroupContext, OpeningClaims, PolynomialGroupClaims, SelectedProverOpeningData,
};
use akita_types::{CommittedGroup, GroupBatchStatement};
use akita_verifier::SetupPolicy;
use arithmetic::evaluate_opt;
use ark_ff::PrimeField;

pub type Commitment = CommittedGroup<Field>;

pub(crate) struct Pcs {
    scheme: AkitaCommitmentScheme<Dense>,
    setup: AkitaProverSetup<Field>,
    backend: CpuBackend<Field, Field>,
    final_profile: GroupCommitPhaseParams,
}

pub(crate) struct PcsVerifier {
    verifier: AkitaVerifier<Dense>,
    selection: OpeningScheduleSelection,
}

pub(crate) enum Role {
    Precommitted,
    Final,
}

pub(crate) struct Oracle {
    pub poly: Mle,
    pub output: CommitOutput<Field, Field>,
}

pub(crate) struct Queries<'a, T> {
    /// Espresso's original evaluation order.
    pub entries: Vec<(&'a T, &'a [Scalar])>,
    /// The single-use index column committed with Akita's final profile.
    pub final_index: usize,
}

#[derive(Clone, Debug)]
pub struct Openings {
    pub evaluations: Vec<Scalar>,
    /// One Akita argument for the entire ordered batch.
    pub proof: Vec<u8>,
}

impl Pcs {
    pub fn setup(n: usize, count: usize, artifact: &[u8]) -> Result<(Self, PcsVerifier)> {
        if integer(Scalar::MODULUS.0) != akita_params::field_modulus::<Field>()? {
            return Err(AkitaError::InvalidSetup("incompatible scalar field".into()));
        }
        let scheme = AkitaCommitmentScheme::<Dense>::from_schedule_artifact(
            artifact,
            ChunkedWitnessCfg::default_non_chunked(),
        )?;
        let column = PolynomialGroupLayout::singleton(n);
        let schedules = scheme.schedules();
        let independent = schedules.resolve_key(&ScheduleLookupKey::single(column))?;
        // A column queried at k points occupies k slots in the root fold.
        let prior = count.checked_sub(1).ok_or_else(|| invalid("empty batch"))?;
        let row = schedules.resolve_key(&ScheduleLookupKey {
            root_accumulated_setup_prefix_len: 0,
            final_group: column,
            precommitteds: vec![independent.profiles().final_group; prior],
        })?;
        let final_profile = row.profiles().final_group;
        let setup = scheme.setup_prover(n, count)?;
        let verifier = PcsVerifier {
            verifier: scheme.verifier(scheme.setup_verifier(&setup)?)?,
            selection: row.selection(),
        };
        let backend = CpuBackend::new(setup.expanded.clone())?;
        Ok((
            Self {
                scheme,
                setup,
                backend,
                final_profile,
            },
            verifier,
        ))
    }

    pub fn commit(&self, poly: Mle, role: Role) -> Result<Oracle> {
        // Both implementations bind adjacent rows first (little-endian MLE).
        let evals: Vec<_> = poly.iter().copied().map(to_akita).collect();
        let dense = DensePoly::from_field_evals(poly.num_vars, &evals)?;
        let source = self.backend.import_source(vec![dense])?;
        let context = match role {
            Role::Precommitted => GroupContext::scheduler_without_precommitted_groups(),
            Role::Final => GroupContext::explicit(&self.final_profile),
        };
        let output = self
            .backend
            .commit(self.scheme.schedules(), &source, context)?;
        Ok(Oracle { poly, output })
    }

    pub fn multi_open(
        &self,
        queries: Queries<'_, Oracle>,
        transcript: &mut Transcript,
    ) -> Result<Openings> {
        let evaluations: Vec<_> = queries
            .entries
            .iter()
            .map(|(oracle, point)| evaluate_opt(&oracle.poly, point))
            .collect();
        let mut handles = Vec::with_capacity(evaluations.len());
        let (session, claims) = queries.bind(&evaluations, transcript, |oracle| {
            handles.push(oracle.output.private_handle.clone());
            oracle.output.committed_group.clone()
        })?;
        let data = SelectedProverOpeningData::from_committed_claims::<Dense>(
            claims,
            handles,
            self.scheme.schedules(),
        )?;
        let proof = self.scheme.batched_prove(
            &self.setup,
            data,
            &self.backend,
            &session,
            BasisMode::Lagrange,
        )?;
        Ok(Openings { evaluations, proof })
    }
}

impl PcsVerifier {
    pub fn verify(
        &self,
        openings: &Openings,
        queries: Queries<'_, Commitment>,
        transcript: &mut Transcript,
    ) -> Result<()> {
        let (session, claims) = queries.bind(&openings.evaluations, transcript, |c| c)?;
        self.verifier.batched_verify(
            &openings.proof,
            &session,
            GroupBatchStatement::new(self.selection, claims)?,
            BasisMode::Lagrange,
            SetupPolicy::Check(None),
        )?;
        Ok(())
    }
}

impl<'a, T> Queries<'a, T> {
    /// Bind Espresso's points and values first. Move the final column and its
    /// value together only for Akita. The prover takes handles in this same order.
    fn bind<C>(
        self,
        evaluations: &[Scalar],
        transcript: &mut Transcript,
        mut commitment: impl FnMut(&'a T) -> C,
    ) -> Result<(Vec<u8>, OpeningClaims<'a, Field, C>)> {
        if evaluations.len() != self.entries.len() {
            return Err(AkitaError::InvalidProof);
        }
        for &(_, point) in &self.entries {
            transcript
                .append_serializable_element(b"eval_point", &point)
                .map_err(invalid)?;
        }
        for value in evaluations {
            transcript
                .append_field_element(b"eval", value)
                .map_err(invalid)?;
        }
        let challenge = transcript
            .get_and_append_challenge(b"akita")
            .map_err(invalid)?;
        let mut session = b"espresso/hyperplonk/akita/fp128/batch/v1".to_vec();
        session.extend(integer(challenge.into_bigint().0).to_le_bytes());

        let mut entries: Vec<_> = self.entries.into_iter().zip(evaluations).collect();
        let suffix = entries
            .get_mut(self.final_index..)
            .filter(|s| !s.is_empty())
            .ok_or(AkitaError::InvalidProof)?;
        suffix.rotate_left(1);
        let groups = entries
            .into_iter()
            .map(|((column, point), &value)| {
                PolynomialGroupClaims::new(
                    point.iter().copied().map(to_akita).collect::<Vec<_>>(),
                    vec![to_akita(value)],
                    commitment(column),
                )
            })
            .collect::<Result<Vec<_>>>()?;
        Ok((session, OpeningClaims::from_groups(groups)?))
    }
}
