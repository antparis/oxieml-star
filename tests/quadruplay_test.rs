use std::process::Command;

use num_complex::Complex64 as C;
use oxieml::parser::parse;
use oxieml::quadruplay::{ImaginaryMatch, QuadruplayError, QuadruplayPlan};
use oxieml::RouteError;

const ZERO: C = C::new(0.0, 0.0);
const ONE: C = C::new(1.0, 0.0);
const I: C = C::new(0.0, 1.0);

#[test]
fn third_arm_is_a_signed_real_offset() {
    let q = QuadruplayPlan::new(ZERO, ONE, None).unwrap();
    assert_eq!(q.evaluate(C::new(3., 2.)), Ok(C::new(7., 0.)));
    assert_eq!(q.evaluate(C::new(3., -2.)), Ok(C::new(-5., 0.)));
    assert_eq!(q.evaluate(C::new(3., 0.)), Ok(ONE));
    assert_eq!(q.evaluate(C::new(0., 2.)), Ok(ONE));
}

#[test]
fn equality_of_imaginary_parts_does_not_survive_exp() {
    let unchained = QuadruplayPlan::new(ZERO, I, None).unwrap();
    let z = C::new(3., 2.);
    let w = z.conj();
    assert_eq!(unchained.evaluate(z).unwrap().im, unchained.evaluate(w).unwrap().im);
    let tail = parse("E(x0,1)").unwrap();
    let plan = QuadruplayPlan::new(ZERO, I, Some(&tail)).unwrap();
    let target_value = plan.evaluate(w).unwrap();
    assert_eq!(plan.match_imaginary(w, target_value.im, 0.), Ok(ImaginaryMatch::Hit(target_value)));
    assert_eq!(plan.match_imaginary(z, target_value.im, 0.), Ok(ImaginaryMatch::Miss));
}

#[test]
fn pruning_cannot_hide_refusals() {
    let overflow = Err(QuadruplayError::Route(RouteError::NonFinite));
    assert!(matches!(QuadruplayPlan::new(ONE, ZERO, None), Err(QuadruplayError::Route(RouteError::LogZero))));
    let q = QuadruplayPlan::new(ZERO, ONE, None).unwrap();
    assert_eq!(q.match_imaginary(C::new(1e308, 1e308), 42., 0.), overflow);
    assert_eq!(q.match_imaginary(C::new(f64::NAN, 1.), 42., 0.), overflow);
    assert_eq!(q.match_imaginary(ONE, f64::INFINITY, 0.), Err(QuadruplayError::BadTarget));
    assert_eq!(q.match_imaginary(ONE, 0., -1.), Err(QuadruplayError::BadTarget));
    let tail = parse("E(1,x0)").unwrap();
    let q = QuadruplayPlan::new(ZERO, ONE, Some(&tail)).unwrap();
    assert_eq!(q.match_imaginary(C::new(1., -1.), 42., 0.), Err(QuadruplayError::Route(RouteError::LogZero)));
}

#[test]
fn guarded_search_agrees_with_full_evaluation_across_compositions() {
    let z_values = [ZERO, ONE, I, C::new(3., 2.), C::new(3., -2.), C::new(1., -1.),
        C::new(1e150, 1e150), C::new(1e308, 1e308)];
    let tails = [None, Some("x0"), Some("E(x0,1)"), Some("E*(0,x0)"), Some("E*(x0,E(0,x0))")];
    let mut pruned = 0;
    for tail in tails {
        let term = tail.map(|s| parse(s).unwrap());
        for x in [ZERO, ONE, I] {
            for y in [ONE, I, C::new(-1., -0.)] {
                let plan = QuadruplayPlan::new(x, y, term.as_ref()).unwrap();
                for z in z_values {
                    for target in [0., -std::f64::consts::FRAC_PI_2, -std::f64::consts::PI, 3.] {
                        let tolerance = 1e-12;
                        let actual = plan.match_imaginary(z, target, tolerance);
                        let expected = plan.evaluate(z).map(|v| {
                            if (v.im - target).abs() <= tolerance { ImaginaryMatch::Hit(v) } else { ImaginaryMatch::Miss }
                        });
                        if actual == Ok(ImaginaryMatch::Pruned) {
                            assert!(matches!(tail, None | Some("x0")));
                            assert_eq!(expected, Ok(ImaginaryMatch::Miss));
                            pruned += 1;
                        } else { assert_eq!(actual, expected); }
                    }
                }
            }
        }
    }
    assert!(pruned > 0);
}

#[test]
fn command_distinguishes_pruned_miss_and_refusal() {
    let run = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_oxieml")).args(args).output().unwrap();
    let plain = run(&["--quad-route", "0", "0,1", "3,2", "--match-imag", "0", "0", "--format", "json"]);
    assert!(plain.status.success());
    assert_eq!(plain.stdout, b"{\"version\":1,\"status\":\"pruned\"}\n");
    let tail = run(&["--quad-route", "0", "0,1", "3,2", "--then", "E(x0,1)", "--match-imag", "0", "0", "--format", "json"]);
    assert!(tail.status.success());
    assert_eq!(tail.stdout, b"{\"version\":1,\"status\":\"miss\"}\n");
    let refusal = run(&["--quad-route", "0", "0", "3,2", "--match-imag", "0", "0"]);
    assert!(!refusal.status.success());
    assert!(String::from_utf8_lossy(&refusal.stderr).contains("LogZero"));
}
