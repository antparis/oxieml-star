//! Regression tests for the eml★ audit of 2026-12-26.
use num_complex::Complex64 as C;
use oxieml::grad::{ParameterizedEmlTree, reconstruct_tree};
use oxieml::tree::EmlNode;
use std::sync::Arc;
use oxieml::simplify::simplify;
use oxieml::symreg::{SymRegConfig, SymRegEngine};
use oxieml::{EvalCtx, LoweredOp};

/// Tiny reader (E, E*, 0, 1, xN), so that the tests do not depend on the crate's parser.
fn t(s: &str) -> oxieml::EmlTree {
    fn go(b: &[u8], i: &mut usize) -> Arc<EmlNode> {
        let c = b[*i]; *i += 1;
        Arc::new(match c {
            b'1' => EmlNode::One, b'0' => EmlNode::Zero,
            b'x' => { *i += 1; EmlNode::Var((b[*i - 1] - b'0') as usize) }
            b'E' => {
                let star = b[*i] == b'*'; if star { *i += 1; }
                *i += 1; let left = go(b, i); *i += 1; let right = go(b, i); *i += 1;
                if star { EmlNode::EmlStar { left, right } } else { EmlNode::Eml { left, right } }
            }
            _ => panic!("{s}", s = c as char),
        })
    }
    oxieml::EmlTree::from_node(go(s.as_bytes(), &mut 0))
}
/// Independent evaluator without clamping; None near overflow, a zero logarithm, or the cut.
fn strict(n: &EmlNode, x: f64, p: &mut impl Iterator<Item = f64>) -> Option<C> {
    Some(match n {
        EmlNode::One | EmlNode::Zero => C::new(p.next()?, 0.0),
        EmlNode::Var(_) => C::new(x, 0.0),
        EmlNode::Eml { left, right } | EmlNode::EmlStar { left, right } => {
            let l = strict(left, x, p)?; let mut r = strict(right, x, p)?;
            if l.re.abs() > 30.0 || r.norm() < 1e-6 || r.norm() > 1e12 { return None; }
            if r.re < 0.0 && r.im != 0.0 && r.im.abs() < 1e-6 { return None; }
            if matches!(n, EmlNode::EmlStar { .. }) { r = r.conj(); }
            if r.im == 0.0 { r.im = 0.0; } // +0: principal value on the cut
            l.exp() - r.ln()
        }
    })
}
struct Rng(u64);
impl Rng {
    fn n(&mut self, k: u64) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 >> 11) % k }
    fn f(&mut self, a: f64, b: f64) -> f64 { a + (b - a) * self.n(1 << 40) as f64 / (1u64 << 40) as f64 }
    fn tree(&mut self, d: u32) -> String {
        if d == 0 || self.n(4) == 0 { return ["1", "0", "x0", "x0"][self.n(4) as usize].into(); }
        format!("E{}({},{})", if self.n(2) == 0 { "*" } else { "" }, self.tree(d - 1), self.tree(d - 1))
    }
}
fn leaves(s: &str) -> Vec<f64> {
    s.replace("x0", "").chars().filter_map(|c| match c { '1' => Some(1.0), '0' => Some(0.0), _ => None }).collect()
}
fn var() -> Box<LoweredOp> { Box::new(LoweredOp::Var(0)) }

#[test]
fn a_lowered_star_equals_tree_on_reals() {
    let tree = t("E*(1,x0)"); let want = tree.eval_real(&EvalCtx::new(&[2.0])).unwrap();
    let got = tree.lower().eval(&[2.0]);
    assert!((got - want).abs() < 1e-12, "eval {got} instead of {want}");
    let got = tree.eval_real_lowered(&EvalCtx::new(&[2.0])).unwrap();
    assert!((got - want).abs() < 1e-12, "stack {got} instead of {want}");
}
#[test]
fn b_conj_is_not_printed_as_minus() {
    let s = t("E*(1,x0)").lower().simplify().to_pretty();
    assert!(!s.contains('-') || s.contains("conj"), "{s}");
    let r = oxieml::compile::compile_to_rust(&t("E*(1,x0)"), "f"); assert!(!r.contains("(-("), "{r}");
}
#[test]
fn c_simplify_keeps_star() {
    let z = [C::new(0.3, 1.1)];
    for s in ["E*(0,x0)", "E*(1,E(E(1,E(x0,1)),1))", "E(E(0,x0),E*(0,x0))", "E(x0,E*(x0,x0))"] {
        let a = t(s); let (u, v) = (a.eval_complex(&z).unwrap(), simplify(&a).eval_complex(&z).unwrap());
        assert!((u - v).norm() < 1e-9, "{s}: {u} became {v}");
    }
}
#[test]
fn d_simplify_keeps_zero() {
    for s in ["E(0,1)", "E(1,E(0,1))"] {
        let a = t(s); let c = EvalCtx::new(&[]);
        let (u, v) = (a.eval_real(&c).unwrap(), simplify(&a).eval_real(&c).unwrap_or(f64::NAN));
        assert!((u - v).abs() < 1e-12, "{s}: {u} became {v}");
    }
}
#[test]
fn e_param_tree_equals_tree() {
    let mut r = Rng(20261226); let (mut n, mut bad) = (0, vec![]);
    for _ in 0..40000 {
        let s = r.tree(4); let tree = t(&s); let mut p = ParameterizedEmlTree::from_topology(&tree, 1.0);
        p.params = leaves(&s); assert_eq!(p.params.len(), p.num_params());
        if reconstruct_tree(&p) != tree { bad.push(format!("{s} rebuilt")); }
        let c = EvalCtx::new(&[r.f(-3.0, 3.0)]);
        if let (Ok(a), Some(_)) = (tree.eval_real(&c), strict(&tree.root, c.as_slice()[0], &mut leaves(&s).into_iter())) {
            if a.abs() > 1e6 { continue; }
            n += 1; let b = p.forward(&c).unwrap_or(f64::NAN);
            if !((a - b).abs() < 1e-9 * a.abs().max(1.0)) { bad.push(format!("{s}: {a} {b}")); }
        }
    }
    println!("e: {n} values, {} mismatches, first {:?}", bad.len(), bad.first()); assert!(bad.is_empty() && n > 5000);
}
#[test]
fn f_star_gradient_matches_finite_differences() {
    let mut r = Rng(77); let (mut n, mut cx, mut bad) = (0, 0, vec![]);
    for _ in 0..60000 {
        let s = r.tree(4); let tree = t(&s); let mut p = ParameterizedEmlTree::from_topology(&tree, 1.0);
        for v in &mut p.params { *v = r.f(0.3, 2.0) * if r.n(3) == 0 { -1.0 } else { 1.0 }; }
        let c = EvalCtx::new(&[r.f(-2.0, 2.0)]);
        let Ok((o, jac)) = p.forward_with_jacobian(&c) else { continue };
        if o.abs() > 1e3 || strict(&tree.root, c.as_slice()[0], &mut p.params.clone().into_iter()).is_none() { continue; }
        for i in 0..jac.len() {
            let fd = |h: f64| { let (mut a, mut b) = (p.clone(), p.clone()); a.params[i] += h; b.params[i] -= h;
                Some((a.forward(&c).ok()? - b.forward(&c).ok()?) / (2.0 * h)) };
            let (Some(u), Some(v)) = (fd(1e-5), fd(5e-6)) else { continue };
            if (u - v).abs() > 1e-5 * u.abs().max(1.0) || u.abs() > 1e4 { continue; } // not smooth here
            n += 1; if s.contains('*') { cx += 1; }
            if (u - jac[i]).abs() > 1e-3 * u.abs().max(1.0) { bad.push(format!("{s} x={c:?} p={:?} #{i}: fd {u} grad {}", p.params, jac[i])); }
        }
    }
    println!("f: {n} derivatives, {cx} with star, {} mismatches, first {:?}", bad.len(), bad.first()); assert!(bad.is_empty() && cx > 5000);
}
#[test]
fn i_lowering_and_simplify_agree_with_tree_on_random_trees() {
    let mut r = Rng(5); let (mut n, mut lo, mut si) = (0, vec![], vec![]);
    for _ in 0..40000 {
        let s = r.tree(4); let tree = t(&s); let x = r.f(0.1, 3.0); let c = EvalCtx::new(&[x]);
        let Ok(a) = tree.eval_real(&c) else { continue };
        if a.abs() > 1e6 || strict(&tree.root, x, &mut leaves(&s).into_iter()).is_none() { continue; }
        n += 1;
        let b = simplify(&tree).eval_real(&c).unwrap_or(f64::NAN);
        if !((a - b).abs() < 1e-7 * a.abs().max(1.0)) { si.push(format!("{s} x={x}: {a} {b}")); }
        let b = tree.lower().simplify().eval(&[x]); // NaN: the real form cannot follow a complex detour
        if b.is_finite() && !((a - b).abs() < 1e-7 * a.abs().max(1.0)) { lo.push(format!("{s} x={x}: {a} {b}")); }
    }
    println!("i: {n} values; simplify {} wrong {:?}; lowered {} wrong {:?}", si.len(), si.first(), lo.len(), lo.first());
    assert!(si.is_empty() && lo.is_empty());
}
#[test]
fn g_printed_formula_is_the_fitted_one() {
    // target exp(x) - ln 2: eml(x, p) with p = 2.
    let xs: Vec<Vec<f64>> = (0..30).map(|i| vec![i as f64 * 0.05]).collect();
    let ys: Vec<f64> = xs.iter().map(|x| x[0].exp() - 2f64.ln()).collect();
    let cfg = SymRegConfig { max_depth: 1, max_iter: 3000, learning_rate: 2e-2, tolerance: 1e-12, seed: Some(7), ..Default::default() };
    let f = SymRegEngine::new(cfg).discover(&xs, &ys, 1).unwrap();
    let best = f.iter().min_by(|a, b| a.mse.total_cmp(&b.mse)).unwrap();
    println!("g: printed {} params {:?} mse {}", best.pretty, best.params, best.mse);
    assert!(best.mse < 1e-8, "mse {}", best.mse);
    assert!(best.pretty.contains("0.693147"), "mse {} but printed {}", best.mse, best.pretty);
}
#[test]
fn h_other_real_paths() {
    let c = LoweredOp::Conj(var());
    assert_eq!(c.eval(&[3.0]), 3.0);
    assert_eq!(c.simplify().eval(&[3.0]), 3.0);
    assert_eq!(c.grad(0).eval(&[3.0]), 1.0);
}
