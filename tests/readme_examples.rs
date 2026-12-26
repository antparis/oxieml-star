//! The README examples, as printed there, plus the depth claims.
use oxieml::{Canonical, EmlTree, EvalCtx};

#[test]
fn quick_start() {
    let x = EmlTree::var(0);
    let exp_x = Canonical::exp(&x);
    let ctx = EvalCtx::new(&[1.0]);
    let result = exp_x.eval_real(&ctx).unwrap();
    assert!((result - std::f64::consts::E).abs() < 1e-10);
    assert_eq!(format!("{}", Canonical::euler()), "eml(1, 1)");
    let y = EmlTree::var(1);
    let ctx = EvalCtx::new(&[1.25, 2.5]);
    for (tree, want) in [(Canonical::add(&x, &y), 3.75), (Canonical::mul(&x, &y), 3.125)] {
        assert!((tree.eval_real(&ctx).unwrap() - want).abs() < 1e-9);
    }
    let lowered = exp_x.lower();
    assert_eq!(lowered.to_pretty(), "exp(x0)");
    assert!((lowered.eval(&[1.0]) - std::f64::consts::E).abs() < 1e-10);
    assert!(oxieml::compile::compile_to_rust(&exp_x, "my_exp").contains("my_exp"));
}

#[test]
fn canonical_star_constructions() {
    use num_complex::Complex64 as C;
    let z = EmlTree::var(0);
    for (name, depth, tree, f) in [
        ("conj", 6, Canonical::conj(&z), (|w: C| w.conj()) as fn(C) -> C),
        ("real_part", 22, Canonical::real_part(&z), |w| C::new(w.re, 0.0)),
        ("mod_squared", 18, Canonical::mod_squared(&z), |w| C::new(w.norm_sqr(), 0.0)),
    ] {
        let mut worst = 0.0f64;
        for w in [C::new(0.7, 0.3), C::new(-1.2, 0.8), C::new(0.4, -2.0), C::new(2.0, 1.5)] {
            let got = tree.eval_complex(&[w]).map(|v| (v - f(w)).norm()).unwrap_or(f64::INFINITY);
            worst = worst.max(got);
        }
        assert_eq!(tree.depth(), depth, "{name}");
        assert!(worst < 1e-12, "{name}: {worst:e}");
    }
}
