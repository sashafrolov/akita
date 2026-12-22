//! Espresso HyperPlonk over Akita's CPU backend and dense fp128 field.
mod field;
pub use field::Scalar;
mod circuit;
mod custom_gate;
mod pcs;
mod product;

use akita_error::AkitaError;
use std::sync::Arc;

pub use circuit::{HyperPlonkIndex, HyperPlonkParams, MockCircuit, SelectorColumn, WitnessColumn};
pub use custom_gate::CustomizedGates;
pub use pcs::{Commitment, Openings};

type Transcript = transcript::IOPTranscript<Scalar>;
type Mle = Arc<ark_poly::DenseMultilinearExtension<Scalar>>;
type Result<T> = std::result::Result<T, AkitaError>;

fn invalid(error: impl std::fmt::Display) -> AkitaError {
    AkitaError::InvalidInput(error.to_string())
}

mod snark;
pub use snark::{preprocess, prove, verify, HyperPlonkProof, ProvingKey, VerifyingKey};
