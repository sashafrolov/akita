#![allow(non_local_definitions)] // arkworks 0.4 MontConfig derive
//! Two representations of the same prime field. Espresso uses arkworks
//! Montgomery residues, Akita accepts canonical integers.
use akita_config::proof_optimized::fp128;
use akita_pcs::CanonicalEncoding;
use ark_ff::{Fp128, MontBackend, MontConfig, PrimeField};

#[derive(MontConfig)]
#[modulus = "340282366920938463463374607429987500001"]
#[generator = "7"]
pub struct Fp128Config;

pub type Scalar = Fp128<MontBackend<Fp128Config, 2>>;

pub(crate) fn integer([lo, hi]: [u64; 2]) -> u128 {
    u128::from(lo) | (u128::from(hi) << 64)
}

pub(crate) fn to_akita(x: Scalar) -> fp128::Field {
    fp128::Field::from_u128_reduced(integer(x.into_bigint().0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ark_ff::UniformRand;

    #[test]
    fn representations_agree() {
        let modulus = akita_params::field_modulus::<fp128::Field>().unwrap();
        assert_eq!(integer(Scalar::MODULUS.0), modulus);
        let mut rng = ark_std::test_rng();
        let minus_one = Scalar::from(modulus - 1);
        assert_eq!(integer(minus_one.into_bigint().0), modulus - 1);
        for x in [Scalar::from(0), Scalar::from(1), minus_one]
            .into_iter()
            .chain((0..64).map(|_| Scalar::rand(&mut rng)))
        {
            assert_eq!(to_akita(x).to_canonical_u128(), integer(x.into_bigint().0));
            assert_eq!(to_akita(x + x), to_akita(x) + to_akita(x));
            assert_eq!(to_akita(x * x), to_akita(x) * to_akita(x));
            assert_eq!(to_akita(x * minus_one), -to_akita(x));
        }
    }
}
