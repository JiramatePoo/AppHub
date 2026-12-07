//! Small f64 math for the color and motion code. The C runtime's `pow`/`exp`/`log`/`atan2`/`sin`/`cos` bring about
//! 45 KB of tables into the exe (measured 2026-12-07, size gate 1 MiB); these series are a few hundred bytes and
//! accurate to ~1e-13 over the ranges used. Never panic: non-finite input gives a non-finite or clamped result.

use std::f64::consts::{FRAC_PI_2, LN_2, PI};

/// Natural log (x > 0; 0 or less gives -inf / NaN like std).
pub fn ln(x: f64) -> f64 {
    if x.is_nan() || x <= 0.0 || !x.is_finite() {
        return if x == 0.0 {
            f64::NEG_INFINITY
        } else if x == f64::INFINITY {
            x
        } else {
            f64::NAN
        };
    }
    // x = m * 2^e with m in [1, 2), subnormals scaled first.
    let (x, adj) = if x < f64::MIN_POSITIVE {
        (x * 18_014_398_509_481_984.0, -54)
    } else {
        (x, 0)
    };
    let bits = x.to_bits();
    let e = ((bits >> 52) & 0x7FF) as i64 - 1023 + adj;
    let mut m = f64::from_bits((bits & 0x000F_FFFF_FFFF_FFFF) | 0x3FF0_0000_0000_0000);
    let mut e = e as f64;
    // Centre m on 1 (m in [0.707, 1.414]) so the series converges fast.
    if m > std::f64::consts::SQRT_2 {
        m /= 2.0;
        e += 1.0;
    }
    // ln(m) = 2 atanh(z), z = (m-1)/(m+1), |z| <= 0.172.
    let z = (m - 1.0) / (m + 1.0);
    let z2 = z * z;
    let mut term = z;
    let mut sum = 0.0;
    let mut k = 1.0;
    while k < 40.0 {
        sum += term / k;
        term *= z2;
        k += 2.0;
    }
    2.0 * sum + e * LN_2
}

/// e^x.
pub fn exp(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    if x > 709.0 {
        return f64::INFINITY;
    }
    if x < -745.0 {
        return 0.0;
    }
    // x = k ln2 + r, |r| <= ln2 / 2.
    let k = (x / LN_2).round();
    let r = x - k * LN_2;
    let mut term = 1.0;
    let mut sum = 1.0;
    let mut n = 1.0;
    while n < 22.0 {
        term *= r / n;
        sum += term;
        n += 1.0;
    }
    // Scale by 2^k in two steps so large |k| stays representable.
    let half = (k / 2.0).trunc();
    sum * pow2(half) * pow2(k - half)
}

fn pow2(k: f64) -> f64 {
    let k = k.clamp(-1022.0, 1023.0) as i64;
    f64::from_bits(((k + 1023) as u64) << 52)
}

/// x^y for x >= 0 (the only case used: color math).
pub fn pow(x: f64, y: f64) -> f64 {
    if x == 0.0 {
        return if y == 0.0 { 1.0 } else { 0.0 };
    }
    if y == 0.0 {
        return 1.0;
    }
    if y == 1.0 {
        return x;
    }
    exp(y * ln(x))
}

/// (sin x, cos x).
pub fn sin_cos(x: f64) -> (f64, f64) {
    if !x.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    // Reduce to [-pi/4, pi/4] plus a quadrant.
    let q = (x / FRAC_PI_2).round();
    let r = x - q * FRAC_PI_2;
    let r2 = r * r;
    let (mut s, mut c) = (r, 1.0);
    let (mut ts, mut tc) = (r, 1.0);
    let mut n = 1.0;
    while n < 20.0 {
        ts *= -r2 / ((2.0 * n) * (2.0 * n + 1.0));
        tc *= -r2 / ((2.0 * n - 1.0) * (2.0 * n));
        s += ts;
        c += tc;
        n += 1.0;
    }
    match (q as i64).rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

fn atan(x: f64) -> f64 {
    if x.is_nan() {
        return x;
    }
    let (inv, a) = if x.abs() > 1.0 { (true, 1.0 / x) } else { (false, x) };
    // Two half-angle steps: |a| <= tan(pi/16) ~ 0.199.
    let a = a / (1.0 + (1.0 + a * a).sqrt());
    let a = a / (1.0 + (1.0 + a * a).sqrt());
    let a2 = a * a;
    let mut term = a;
    let mut sum = 0.0;
    let mut k = 1.0;
    while k < 40.0 {
        sum += term / k;
        term *= -a2;
        k += 2.0;
    }
    let r = 4.0 * sum;
    if inv { FRAC_PI_2.copysign(x) - r } else { r }
}

/// atan2(y, x) in (-pi, pi].
pub fn atan2(y: f64, x: f64) -> f64 {
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    if x > 0.0 {
        atan(y / x)
    } else if x < 0.0 {
        if y >= 0.0 { atan(y / x) + PI } else { atan(y / x) - PI }
    } else if y > 0.0 {
        FRAC_PI_2
    } else if y < 0.0 {
        -FRAC_PI_2
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-12 * b.abs().max(1.0)
    }

    #[test]
    fn matches_std() {
        for i in 1..2000 {
            let x = i as f64 * 0.137;
            assert!(close(ln(x), x.ln()), "ln {x}");
            assert!(close(exp(x / 30.0 - 20.0), (x / 30.0 - 20.0).exp()), "exp {x}");
            assert!(close(pow(x, 0.42), x.powf(0.42)), "pow {x}");
            assert!(close(pow(x / 100.0, 2.4), (x / 100.0).powf(2.4)), "pow2 {x}");
            let a = x - 130.0;
            let (s, c) = sin_cos(a);
            assert!((s - a.sin()).abs() < 1e-12 && (c - a.cos()).abs() < 1e-12, "sincos {a}");
            let (yy, xx) = (a.sin() * x, a.cos() * 3.0);
            assert!((atan2(yy, xx) - yy.atan2(xx)).abs() < 1e-12, "atan2 {yy} {xx}");
        }
        assert_eq!(atan2(0.0, -1.0), PI);
        assert_eq!(atan2(1.0, 0.0), FRAC_PI_2);
        assert_eq!(pow(0.0, 2.0), 0.0);
        assert!(ln(0.0).is_infinite() && ln(-1.0).is_nan() && exp(f64::NAN).is_nan());
        assert_eq!(exp(1000.0), f64::INFINITY);
        assert_eq!(exp(-1000.0), 0.0);
        assert!(close(ln(1e-310), 1e-310f64.ln()));
    }
}
