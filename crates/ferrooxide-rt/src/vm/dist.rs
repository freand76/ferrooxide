//! The `$dist_*` and `$urandom` generators (IEEE 1800-2017 20.15, 18.13).

/// IEEE 1364-2005 (17.9.3 / annex) `uniform`: the seed is a 32-bit long (the standard's
/// C code, with `long` taken as 32 bits).
pub(super) fn uniform(seed: &mut i32, start: f64, end: f64) -> f64 {
    let d = 0.00000011920928955078125f64;
    if *seed == 0 {
        *seed = 259341593;
    }
    let (a, b) = if start >= end { (0.0, 2147483647.0) } else { (start, end) };
    *seed = seed.wrapping_mul(69069).wrapping_add(1);
    let st = ((*seed as u32) >> 9) | 0x3f800000;
    let c = f32::from_bits(st) as f64;
    let c = c + c * d;
    (b - a) * (c - 1.0) + a
}

/// `rtl_dist_uniform` of the standard ($random).
pub(super) fn rtl_dist_uniform(seed: &mut i32, start: i32, end: i32) -> i32 {
    if start >= end {
        return start;
    }
    let floor = |r: f64| if r >= 0.0 { r as i64 } else { (r - 1.0) as i64 };
    if end != i32::MAX {
        let end = end as i64 + 1;
        let r = uniform(seed, start as f64, end as f64);
        floor(r).clamp(start as i64, end - 1) as i32
    } else if start != i32::MIN {
        let start = start as i64 - 1;
        let r = uniform(seed, start as f64, end as f64) + 1.0;
        floor(r).clamp(start + 1, end as i64) as i32
    } else {
        let r = (uniform(seed, start as f64, end as f64) + 2147483648.0) / 4294967295.0;
        let r = r * 4294967296.0 - 2147483648.0;
        floor(r) as i32
    }
}

/// `rtl_dist_*` of the standard (IEEE 1800-2017 annex N): the value and a warning for
/// arguments out of range.
pub(super) fn dist(kind: crate::Dist, seed: &mut i32, a: i32, b: i32) -> (i32, Option<&'static str>) {
    use crate::Dist as D;
    // (a real result rounded to the nearest integer, halves away from zero)
    let round = |r: f64| if r >= 0.0 { (r + 0.5) as i32 } else { -((-r + 0.5) as i32) };
    match kind {
        D::Uniform => (rtl_dist_uniform(seed, a, b), None),
        D::Normal => (round(normal(seed, a, b)), None),
        D::Exponential if a > 0 => (round(exponential(seed, a)), None),
        D::Exponential => (0, Some("Exponential distribution must have a positive mean")),
        D::Poisson if a > 0 => (poisson(seed, a), None),
        D::Poisson => (0, Some("Poisson distribution must have a positive mean")),
        D::ChiSquare if a > 0 => (round(chi_square(seed, a)), None),
        D::ChiSquare => (0, Some("Chi_square distribution must have positive degree of freedom")),
        D::T if a > 0 => {
            let chi2 = chi_square(seed, a);
            let root = (chi2 / a as f64).sqrt();
            (round(normal(seed, 0, 1) / root), None)
        }
        D::T => (0, Some("t distribution must have positive degree of freedom")),
        D::Erlang if a > 0 => {
            let mut x = 1.0;
            for _ in 0..a {
                x *= uniform(seed, 0.0, 1.0);
            }
            (round(-(b as f64) * x.ln() / a as f64), None)
        }
        D::Erlang => (0, Some("k-stage erlangian distribution must have positive k")),
    }
}

/// A normally distributed value (IEEE 1364-2005 17.9.3, `$dist_normal`).
pub(super) fn normal(seed: &mut i32, mean: i32, deviation: i32) -> f64 {
    let (mut v1, mut s) = (0.0, 1.0);
    while s >= 1.0 || s == 0.0 {
        v1 = uniform(seed, -1.0, 1.0);
        let v2 = uniform(seed, -1.0, 1.0);
        s = v1 * v1 + v2 * v2;
    }
    let s = v1 * (-2.0 * s.ln() / s).sqrt();
    s * deviation as f64 + mean as f64
}

/// An exponentially distributed value (`$dist_exponential`).
pub(super) fn exponential(seed: &mut i32, mean: i32) -> f64 {
    let n = uniform(seed, 0.0, 1.0);
    if n != 0.0 { -n.ln() * mean as f64 } else { n }
}

/// A Poisson distributed value (`$dist_poisson`).
pub(super) fn poisson(seed: &mut i32, mean: i32) -> i32 {
    let mut n = 0;
    let p = (-(mean as f64)).exp();
    let mut q = uniform(seed, 0.0, 1.0);
    while p < q {
        n += 1;
        q *= uniform(seed, 0.0, 1.0);
    }
    n
}

/// A chi-square distributed value (`$dist_chi_square`).
pub(super) fn chi_square(seed: &mut i32, deg_of_free: i32) -> f64 {
    let mut x = if deg_of_free % 2 != 0 {
        let x = normal(seed, 0, 1);
        x * x
    } else {
        0.0
    };
    let mut k = 2;
    while k <= deg_of_free {
        x += 2.0 * exponential(seed, 1);
        k += 2;
    }
    x
}

/// $urandom / $urandom_range: uniform over [start, end + 1) (18.13.1 and 18.13.2 leave the
/// generator open; this one uses `uniform` on the seed).
pub(super) fn urandom(seed: &mut i32, start: u32, end: u32) -> u32 {
    if start >= end {
        return start;
    }
    let r = uniform(seed, start as f64, end as f64 + 1.0);
    (r as u64).min(end as u64) as u32
}
