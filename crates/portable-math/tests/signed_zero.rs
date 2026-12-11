//! Signed zeros and branch cuts: the bits each maths function must give at a zero of either sign,
//! fixed from the standards before this test was run (issue #5).
//!
//! A last-bit difference in a sine is a 16th-digit wobble, but the sign of a zero is not: the
//! angle `atan2(±0, -1)` is +π or -π, half a turn apart. So each case below names the clause it
//! comes from, and the test checks the exact bits, not a tolerance.
//!
//! Sources, opened for this test:
//! - **C11 Annex F** (ISO/IEC 9899:2011, the public committee draft N1570 of 12 April 2011,
//!   <https://www.open-std.org/jtc1/sc22/wg14/www/docs/n1570.pdf>), clauses F.9.4 and F.10.
//!   "±" in an argument and in the result means the result has the argument's sign (F.10 ¶12).
//!   Where Annex F says a function returns π, π/2 or 3π/4, the expected bits here are that value
//!   rounded to the nearest double (`std::f64::consts::PI` and the exact halving of it).
//! - **The Rust documentation** of `f64::max` and `f64::min` (Rust 1.98.1).
//!
//! Not re-opened: IEEE 754 itself. Where a case rests on it (the square root of -0, the sign of a
//! zero from rounding to an integer, the sum of two zeros), the comment says so and names the
//! Annex F clause that defers to it.
//!
//! Every argument goes through `black_box`, so the compiler cannot work the answer out while it
//! builds the test: what is tested is the code that runs, on this machine.
//!
//! **The lab's convention where the standards leave a choice.** Two choices are open:
//! 1. `max` and `min` of +0 and -0. Annex F (F.10.9.2, note 374) says fmax "ideally" returns +0
//!    but does not require it, and Rust's `f64::max` and `f64::min` say "either input may be
//!    returned non-deterministically". So the sign of such a zero is not portable. The convention:
//!    an instrument never lets the sign of a zero that came from `max`, `min` or `clamp` decide a
//!    reading. Where the sign could reach `atan2`, `copysign`, `signum`, a division or a reading,
//!    the instrument first adds `+0.0`, which turns -0 into +0 (case `adding_plus_zero`).
//! 2. An angle exactly on the cut of `atan2`. Annex F fixes the bits (±π), but -π and +π are the
//!    same direction, and which one a program reaches depends on the sign of a zero that the
//!    arithmetic before it produced. The convention, the same in every instrument that reports an
//!    angle: angles lie in (-180°, 180°] (or (-π, π]), so an exact -180° is reported as +180°, and
//!    a zero angle is reported as +0. `ramachandran` 0.2.0 and later follow it.

use std::hint::black_box as b;

const PI: u64 = 0x4009_21FB_5444_2D18; // std::f64::consts::PI
const HALF_PI: u64 = 0x3FF9_21FB_5444_2D18; // PI / 2, exact
const QUARTER_3PI: u64 = 0x4002_D97C_7F33_21D2; // 3 PI / 4 rounded to nearest
const QUARTER_PI: u64 = 0x3FE9_21FB_5444_2D18; // PI / 4, exact
const NEG: u64 = 0x8000_0000_0000_0000;
const P0: u64 = 0; // +0
const N0: u64 = NEG; // -0
const ONE: u64 = 0x3FF0_0000_0000_0000;
const INF: u64 = 0x7FF0_0000_0000_0000;

fn bits(x: f64) -> u64 {
    x.to_bits()
}

/// Checks one case, naming it and its clause on failure.
#[track_caller]
fn case(what: &str, clause: &str, got: f64, want: u64) {
    assert!(
        got.to_bits() == want,
        "{what} gave {got:e} (bits {:#018x}), {clause} wants bits {want:#018x} ({:e})",
        got.to_bits(),
        f64::from_bits(want)
    );
}

#[test]
fn the_constants_are_the_rounded_values() {
    assert_eq!(bits(std::f64::consts::PI), PI);
    assert_eq!(bits(std::f64::consts::FRAC_PI_2), HALF_PI);
    assert_eq!(bits(std::f64::consts::FRAC_PI_4), QUARTER_PI);
    // 3π/4 rounded to the nearest double is 2.356194490192344837 (bits 0x4002D97C7F3321D2): it
    // lies 9.2e-17 below 3π/4, well inside half a unit in the last place (2.2e-16).
    assert_eq!(bits(3.0 * std::f64::consts::PI / 4.0), QUARTER_3PI);
}

#[test]
fn atan2_on_and_beside_its_cut() {
    bench_portable_math::anchor();
    // F.10.1.4: all four signs of two zero arguments.
    let f = |y: f64, x: f64| b(y).atan2(b(x));
    case("atan2(+0, +0)", "F.10.1.4", f(0.0, 0.0), P0);
    case("atan2(-0, +0)", "F.10.1.4", f(-0.0, 0.0), N0);
    case("atan2(+0, -0)", "F.10.1.4", f(0.0, -0.0), PI);
    case("atan2(-0, -0)", "F.10.1.4", f(-0.0, -0.0), PI | NEG);
    // A zero y with a non-zero x: the cut is the negative x axis.
    case("atan2(+0, -1)", "F.10.1.4", f(0.0, -1.0), PI);
    case("atan2(-0, -1)", "F.10.1.4", f(-0.0, -1.0), PI | NEG);
    case("atan2(+0, 1)", "F.10.1.4", f(0.0, 1.0), P0);
    case("atan2(-0, 1)", "F.10.1.4", f(-0.0, 1.0), N0);
    // A zero x: the sign of the zero does not matter.
    case("atan2(-1, +0)", "F.10.1.4", f(-1.0, 0.0), HALF_PI | NEG);
    case("atan2(-1, -0)", "F.10.1.4", f(-1.0, -0.0), HALF_PI | NEG);
    case("atan2(1, +0)", "F.10.1.4", f(1.0, 0.0), HALF_PI);
    case("atan2(1, -0)", "F.10.1.4", f(1.0, -0.0), HALF_PI);
    // Infinities.
    case("atan2(+1, -inf)", "F.10.1.4", f(1.0, f64::NEG_INFINITY), PI);
    case("atan2(-1, -inf)", "F.10.1.4", f(-1.0, f64::NEG_INFINITY), PI | NEG);
    case("atan2(-1, +inf)", "F.10.1.4", f(-1.0, f64::INFINITY), N0);
    case("atan2(+inf, -inf)", "F.10.1.4", f(f64::INFINITY, f64::NEG_INFINITY), QUARTER_3PI);
    case("atan2(-inf, +inf)", "F.10.1.4", f(f64::NEG_INFINITY, f64::INFINITY), QUARTER_PI | NEG);
}

#[test]
fn odd_functions_keep_the_sign_of_zero() {
    bench_portable_math::anchor();
    for (z, want) in [(0.0_f64, P0), (-0.0, N0)] {
        let s = if want == P0 { "+0" } else { "-0" };
        case(&format!("sin({s})"), "F.10.1.6", b(z).sin(), want);
        case(&format!("tan({s})"), "F.10.1.7", b(z).tan(), want);
        case(&format!("asin({s})"), "F.10.1.2", b(z).asin(), want);
        case(&format!("atan({s})"), "F.10.1.3", b(z).atan(), want);
        case(&format!("sinh({s})"), "F.10.2.5", b(z).sinh(), want);
        case(&format!("tanh({s})"), "F.10.2.6", b(z).tanh(), want);
        case(&format!("asinh({s})"), "F.10.2.2", b(z).asinh(), want);
        case(&format!("atanh({s})"), "F.10.2.3", b(z).atanh(), want);
        case(&format!("expm1({s})"), "F.10.3.3", b(z).exp_m1(), want);
        case(&format!("log1p({s})"), "F.10.3.9", b(z).ln_1p(), want);
        case(&format!("cbrt({s})"), "F.10.4.1", b(z).cbrt(), want);
        case(&format!("erf({s})"), "F.10.5.1", bench_portable_math::erf(b(z)), want);
        // fmod(±0, y) is ±0 for y not zero; Rust's % on f64 is fmod.
        case(&format!("fmod({s}, 3)"), "F.10.7.1", b(z) % b(3.0), want);
        // The rounding functions keep a zero's sign.
        case(&format!("floor({s})"), "F.10.6.2", b(z).floor(), want);
        case(&format!("ceil({s})"), "F.10.6.1", b(z).ceil(), want);
        case(&format!("round({s})"), "F.10.6.6", b(z).round(), want);
        case(&format!("trunc({s})"), "F.10.6.8", b(z).trunc(), want);
        // sqrt is IEC 60559's square root (F.3, F.10.4.5); IEEE 754 makes sqrt(-0) = -0
        // (not re-opened).
        case(&format!("sqrt({s})"), "F.10.4.5 -> IEEE 754 squareRoot", b(z).sqrt(), want);
        // tgamma(±0) = ±inf.
        case(&format!("tgamma({s})"), "F.10.5.4", bench_portable_math::tgamma(b(z)), INF | (want & NEG));
    }
}

#[test]
fn even_functions_and_logs_at_zero() {
    bench_portable_math::anchor();
    for z in [0.0_f64, -0.0] {
        case("cos(±0)", "F.10.1.5", b(z).cos(), ONE);
        case("cosh(±0)", "F.10.2.4", b(z).cosh(), ONE);
        case("exp(±0)", "F.10.3.1", b(z).exp(), ONE);
        case("log(±0)", "F.10.3.7", b(z).ln(), INF | NEG);
        case("log10(±0)", "F.10.3.8", b(z).log10(), INF | NEG);
        case("log2(±0)", "F.10.3.10", b(z).log2(), INF | NEG);
        // hypot(x, ±0) is fabs(x), and fabs(±0) is +0.
        case("hypot(-0, ±0)", "F.10.4.3, F.10.4.2", b(-0.0_f64).hypot(b(z)), P0);
        case("hypot(-3, ±0)", "F.10.4.3", b(-3.0_f64).hypot(b(z)), bits(3.0));
    }
    // Zeros that the functions produce from non-zero arguments are +0.
    case("acos(1)", "F.10.1.1", b(1.0_f64).acos(), P0);
    case("acosh(1)", "F.10.2.1", b(1.0_f64).acosh(), P0);
    case("log(1)", "F.10.3.7", b(1.0_f64).ln(), P0);
    case("log10(1)", "F.10.3.8", b(1.0_f64).log10(), P0);
    case("log2(1)", "F.10.3.10", b(1.0_f64).log2(), P0);
    case("atanh(+1)", "F.10.2.3", b(1.0_f64).atanh(), INF);
    case("atanh(-1)", "F.10.2.3", b(-1.0_f64).atanh(), INF | NEG);
    case("log1p(-1)", "F.10.3.9", b(-1.0_f64).ln_1p(), INF | NEG);
}

#[test]
fn pow_at_zero_and_at_minus_one() {
    bench_portable_math::anchor();
    let p = |x: f64, y: f64| b(x).powf(b(y));
    // F.10.4.4, in the order the clause lists them.
    case("pow(-0, -3)", "F.10.4.4 (odd integer < 0)", p(-0.0, -3.0), INF | NEG);
    case("pow(+0, -3)", "F.10.4.4 (odd integer < 0)", p(0.0, -3.0), INF);
    case("pow(-0, -2)", "F.10.4.4 (< 0, not odd)", p(-0.0, -2.0), INF);
    case("pow(-0, -0.5)", "F.10.4.4 (< 0, not odd)", p(-0.0, -0.5), INF);
    case("pow(-0, -inf)", "F.10.4.4", p(-0.0, f64::NEG_INFINITY), INF);
    case("pow(-0, 3)", "F.10.4.4 (odd integer > 0)", p(-0.0, 3.0), N0);
    case("pow(+0, 3)", "F.10.4.4 (odd integer > 0)", p(0.0, 3.0), P0);
    case("pow(-0, 2)", "F.10.4.4 (> 0, not odd)", p(-0.0, 2.0), P0);
    case("pow(-0, 0.5)", "F.10.4.4 (> 0, not odd)", p(-0.0, 0.5), P0);
    case("pow(-1, +inf)", "F.10.4.4", p(-1.0, f64::INFINITY), ONE);
    case("pow(-1, -inf)", "F.10.4.4", p(-1.0, f64::NEG_INFINITY), ONE);
    case("pow(+1, NaN)", "F.10.4.4", p(1.0, f64::NAN), ONE);
    case("pow(NaN, +0)", "F.10.4.4", p(f64::NAN, 0.0), ONE);
    case("pow(NaN, -0)", "F.10.4.4", p(f64::NAN, -0.0), ONE);
    case("pow(-inf, -3)", "F.10.4.4", p(f64::NEG_INFINITY, -3.0), N0);
    case("pow(-inf, -2)", "F.10.4.4", p(f64::NEG_INFINITY, -2.0), P0);
    // A negative base with a non-integer power has no real value: NaN, any sign (F.10.4.4).
    assert!(p(-8.0, 1.0 / 3.0).is_nan(), "pow(-8, 1/3) must be NaN (F.10.4.4)");
    assert!(p(-0.5, 2.5).is_nan(), "pow(-0.5, 2.5) must be NaN (F.10.4.4)");
}

#[test]
fn copysign_and_the_sum_of_zeros() {
    // copysign is IEC 60559's (F.10.8.1); it copies the sign bit, of a zero too.
    case("copysign(1, -0)", "F.10.8.1", b(1.0_f64).copysign(b(-0.0)), ONE | NEG);
    case("copysign(-0, +0)", "F.10.8.1", b(-0.0_f64).copysign(b(0.0)), P0);
    case("copysign(+0, -1)", "F.10.8.1", b(0.0_f64).copysign(b(-1.0)), N0);
    // 0 - 0 is +0 except when rounding downward (F.9.4, note 370); likewise x - x for any finite
    // x. -0 + +0 is +0 in round-to-nearest (IEEE 754, not re-opened).
    case("+0 - +0", "F.9.4 note 370", b(0.0_f64) - b(0.0), P0);
    case("5 - 5", "F.9.4 note 370", b(5.0_f64) - b(5.0), P0);
    case("-0 + +0", "IEEE 754 (sum of opposite zeros)", b(-0.0_f64) + b(0.0), P0);
    case("-0 + -0", "IEEE 754 (sum of like zeros)", b(-0.0_f64) + b(-0.0), N0);
    // A product or a quotient takes the sign of the signs: an exact zero can come out negative.
    case("-1 * +0", "IEEE 754 (sign of a product)", b(-1.0_f64) * b(0.0), N0);
    case("+0 / -2", "IEEE 754 (sign of a quotient)", b(0.0_f64) / b(-2.0), N0);
}

#[test]
fn adding_plus_zero_is_the_conventions_tool() {
    // The convention's normalisation: x + 0.0 changes nothing but the sign of a zero.
    case("-0 + 0", "convention", b(-0.0_f64) + 0.0, P0);
    case("+0 + 0", "convention", b(0.0_f64) + 0.0, P0);
    case("-2.5 + 0", "convention", b(-2.5_f64) + 0.0, bits(-2.5));
    // So atan2 of a normalised zero sits on one side of the cut, whatever sign the zero had.
    let y = b(-1.0_f64) * b(0.0); // -0, as a product can make it
    case("atan2(-0 + 0, -1)", "convention", (y + 0.0).atan2(b(-1.0)), PI);
}

#[test]
fn rounding_to_an_integer_keeps_the_sign_of_the_operand() {
    // ceil, floor, round and trunc of a non-integer between -1 and 0 give a zero with the sign of
    // the operand. Annex F describes them through IEC 60559's rounding to an integer (F.10.6.1 ¶3,
    // F.10.6.6 ¶3, F.10.6.8); the sign rule itself is IEEE 754's (not re-opened).
    case("ceil(-0.5)", "F.10.6.1 -> IEEE 754", b(-0.5_f64).ceil(), N0);
    case("trunc(-0.5)", "F.10.6.8 -> IEEE 754", b(-0.5_f64).trunc(), N0);
    case("round(-0.4)", "F.10.6.6 -> IEEE 754", b(-0.4_f64).round(), N0);
    case("floor(0.5)", "F.10.6.2 -> IEEE 754", b(0.5_f64).floor(), P0);
    case("floor(-0.5)", "F.10.6.2", b(-0.5_f64).floor(), bits(-1.0));
}

#[test]
fn max_and_min_of_two_zeros_are_a_zero_of_either_sign() {
    // F.10.9.2 note 374 and Rust's f64::max/min leave the sign open, so only "a zero" is
    // required here. What this machine gives is printed (cargo test -- --nocapture) for the record;
    // the convention above keeps that sign out of every reading.
    let mut seen = vec![];
    for (x, y) in [(0.0_f64, -0.0_f64), (-0.0, 0.0)] {
        let (mx, mn) = (b(x).max(b(y)), b(x).min(b(y)));
        assert!(mx == 0.0 && mn == 0.0, "max/min of two zeros must be a zero");
        seen.push(format!(
            "max({x:?}, {y:?}) = {mx:?}, min({x:?}, {y:?}) = {mn:?}, clamp(-0, 0, 1) = {:?}",
            b(-0.0_f64).clamp(b(0.0), b(1.0))
        ));
    }
    println!("{} {}: {}", std::env::consts::OS, std::env::consts::ARCH, seen.join("; "));
}

#[test]
fn the_exported_functions_and_the_std_methods_give_the_same_bits() {
    // std's sin, atan2, powf ... reach the C names this crate defines, so they must give the same
    // bits as calling the definitions directly, at every signed-zero argument above.
    use bench_portable_math as pm;
    bench_portable_math::anchor();
    let args = [0.0_f64, -0.0, 1.0, -1.0, 0.5, -0.5, -3.0, 3.0, f64::INFINITY, f64::NEG_INFINITY];
    let one: [(&str, fn(f64) -> f64, extern "C" fn(f64) -> f64); 14] = [
        ("sin", f64::sin, pm::sin),
        ("cos", f64::cos, pm::cos),
        ("tan", f64::tan, pm::tan),
        ("asin", f64::asin, pm::asin),
        ("acos", f64::acos, pm::acos),
        ("atan", f64::atan, pm::atan),
        ("sinh", f64::sinh, pm::sinh),
        ("tanh", f64::tanh, pm::tanh),
        ("exp", f64::exp, pm::exp),
        ("expm1", f64::exp_m1, pm::expm1),
        ("ln", f64::ln, pm::log),
        ("log1p", f64::ln_1p, pm::log1p),
        ("cbrt", f64::cbrt, pm::cbrt),
        ("atanh", f64::atanh, pm::atanh),
    ];
    for (name, std_f, c_f) in one {
        for x in args {
            let (s, c) = (std_f(b(x)), c_f(b(x)));
            assert!(s.to_bits() == c.to_bits() || (s.is_nan() && c.is_nan()), "{name}({x:?}): std {s:?}, exported {c:?}");
        }
    }
    for y in args {
        for x in args {
            let (s, c) = (b(y).atan2(b(x)), pm::atan2(b(y), b(x)));
            assert!(s.to_bits() == c.to_bits() || (s.is_nan() && c.is_nan()), "atan2({y:?}, {x:?}): std {s:?}, exported {c:?}");
            let (s, c) = (b(y).powf(b(x)), pm::pow(b(y), b(x)));
            assert!(s.to_bits() == c.to_bits() || (s.is_nan() && c.is_nan()), "pow({y:?}, {x:?}): std {s:?}, exported {c:?}");
            let (s, c) = (b(y).hypot(b(x)), pm::hypot(b(y), b(x)));
            assert!(s.to_bits() == c.to_bits() || (s.is_nan() && c.is_nan()), "hypot({y:?}, {x:?}): std {s:?}, exported {c:?}");
        }
    }
}

#[test]
fn the_f32_forms_follow_the_same_clauses() {
    bench_portable_math::anchor();
    let pi = std::f32::consts::PI.to_bits();
    let neg = 0x8000_0000_u32;
    let f = |y: f32, x: f32| b(y).atan2(b(x)).to_bits();
    assert_eq!(f(0.0, 0.0), 0, "atan2f(+0, +0) = +0 (F.10.1.4)");
    assert_eq!(f(-0.0, 0.0), neg, "atan2f(-0, +0) = -0 (F.10.1.4)");
    assert_eq!(f(0.0, -0.0), pi, "atan2f(+0, -0) = +pi (F.10.1.4)");
    assert_eq!(f(-0.0, -0.0), pi | neg, "atan2f(-0, -0) = -pi (F.10.1.4)");
    assert_eq!(f(-0.0, -1.0), pi | neg, "atan2f(-0, -1) = -pi (F.10.1.4)");
    assert_eq!(b(-0.0_f32).sin().to_bits(), neg, "sinf(-0) = -0 (F.10.1.6)");
    assert_eq!(b(-0.0_f32).sqrt().to_bits(), neg, "sqrtf(-0) = -0 (IEEE 754, F.10.4.5)");
    assert_eq!(b(-0.0_f32).powf(b(3.0)).to_bits(), neg, "powf(-0, 3) = -0 (F.10.4.4)");
    assert_eq!(b(-0.0_f32).powf(b(-3.0)).to_bits(), f32::NEG_INFINITY.to_bits(), "powf(-0, -3) = -inf (F.10.4.4)");
    assert_eq!(b(-0.0_f32).powf(b(0.5)).to_bits(), 0, "powf(-0, 0.5) = +0 (F.10.4.4)");
}
