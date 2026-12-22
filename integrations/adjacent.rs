//! Vanilla PLONK benchmark shared by the arkworks 0.4 and 0.5 consumers.
use std::ops::{Add, Mul, Neg};

/// Keep Espresso's draw order, including the unused B draw after row zero.
/// The only state carried between rows is A from the previous row.
pub fn rows<F>(n: usize, mut draw: impl FnMut() -> F) -> impl Iterator<Item = ([F; 3], [F; 5])>
where
    F: Copy + Add<Output = F> + Mul<Output = F> + Neg<Output = F>,
{
    let mut previous_a = None;
    (0..n).map(move |_| {
        let [l, r, o, m] = std::array::from_fn(|_| draw());
        let [a, fresh_b, c] = std::array::from_fn(|_| draw());
        let b = previous_a.replace(a).unwrap_or(fresh_b);
        let constant = -(l * a + r * b + o * c + m * a * b);
        ([a, b, c], [l, r, o, m, constant])
    })
}

/// Swap A[i] with B[i+1]. B[0], A[n-1], C and any padding are fixed.
pub fn permutation_column(n: usize, column: usize) -> impl Iterator<Item = u64> {
    let n = n as u64;
    (0..n).map(move |i| match column {
        0 if i + 1 < n => n + i + 1,
        1 if i > 0 => i - 1,
        _ => column as u64 * n + i,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjacent_rows_obey_the_gate_and_exact_copy_cycles() {
        for n in [1, 2, 16] {
            let mut draws = 1i64..;
            let mut wires = vec![0; 3 * n];
            for (i, ([a, b, c], [l, r, o, m, k])) in rows(n, || draws.next().unwrap()).enumerate() {
                assert_eq!(l * a + r * b + o * c + m * a * b + k, 0);
                wires[i] = a;
                wires[n + i] = b;
                wires[2 * n + i] = c;
            }
            let perm: Vec<_> = (0..4).flat_map(|j| permutation_column(n, j)).collect();
            let mut expected: Vec<_> = (0..4 * n as u64).collect();
            for i in 1..n {
                expected.swap(i - 1, n + i);
            }
            assert_eq!(perm, expected);
            for (i, value) in wires.iter().enumerate() {
                assert_eq!(*value, wires[perm[i] as usize]);
            }
        }
    }
}
