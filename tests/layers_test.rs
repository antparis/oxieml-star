use std::process::Command;

use num_complex::Complex64 as C;
use oxieml::{Observation,RouteError,RoutePlan,layers::LayerPlan,parser::parse};

#[test]
fn real_requirement_flows_through_three_gates() {
    let tree=parse("E*(E*(x0,1),E*(0,1))").unwrap();
    let layer=LayerPlan::from_tree(&tree).unwrap();
    let ordinary=RoutePlan::from_tree_mixed_strict(&tree,Observation::Real).unwrap();
    let (a,t)=layer.evaluate(&[C::new(0.25,0.)],Observation::Real).unwrap();
    assert_eq!(a,ordinary.evaluate_reference(&[C::new(0.25,0.)]).unwrap());
    assert_eq!((t.real_gates,t.full_gates,t.scalar_exp,t.magnitude_only_log,t.skipped_mirrors),(3,0,3,3,3));
    let input=[C::new(0.,std::f64::consts::PI)];
    let (b,t)=layer.evaluate(&input,Observation::Real).unwrap();
    assert_eq!(b,ordinary.evaluate_reference(&input).unwrap());
    assert_ne!(b,layer.evaluate(&[C::new(0.,0.)],Observation::Real).unwrap().0);
    assert_eq!((t.real_gates,t.full_gates),(2,1));
}

#[test]
fn layered_values_and_refusals_match_reference_bit_for_bit() {
    let expressions=[
        "E*(E*(x0,1),E*(0,1))","E(E(x0,1),0)","E*(E(x0,1),x1)",
        "E(E*(x0,x1),1)","E*(0,E*(x0,1))","E*(x0,x1)",
        "E(E*(x0,1),E*(x1,1))","E(E*(x0,x1),E(1,x0))",
    ];
    let points=[C::new(0.,0.),C::new(0.,-0.),C::new(-1.,0.),
        C::new(-1.,-0.),C::new(-1.,1e-14),C::new(-1.,-1e-14),
        C::new(0.,std::f64::consts::PI),C::new(0.25,0.),C::new(2.,2.),
        C::new(750.,0.),C::new(-750.,-0.),C::new(f64::MAX,f64::MAX),
        C::new(f64::NAN,0.),C::new(0.,f64::INFINITY)];
    let bits=|z:C|(z.re.to_bits(),z.im.to_bits());
    for expr in expressions {
        let t=parse(expr).unwrap();
        let layers=LayerPlan::from_tree(&t).unwrap();
        for obs in [Observation::Full,Observation::Real,Observation::Imaginary,Observation::SquaredModulus] {
            let reference=RoutePlan::from_tree_mixed_strict(&t,obs).unwrap();
            for a in points { for b in points {
                let input=[a,b];
                assert_eq!(
                    layers.evaluate(&input,obs).map(|x|bits(x.0)),
                    reference.evaluate_reference(&input).map(bits),
                    "{expr} {obs:?} {input:?}",
                );
            }}
        }
    }
}

#[test]
fn layered_demand_preserves_refusal_priority() {
    let plan=LayerPlan::from_tree(&parse("E(x0,0)").unwrap()).unwrap();
    assert_eq!(plan.evaluate(&[],Observation::Real).unwrap_err(),RouteError::MissingVariable(0));
    assert_eq!(plan.evaluate(&[C::new(1000.,0.)],Observation::Real).unwrap_err(),RouteError::NonFinite);
    assert_eq!(plan.evaluate(&[C::new(0.,0.)],Observation::Real).unwrap_err(),RouteError::LogZero);
}

#[test]
fn layered_cli_is_explicit_and_keeps_json_results() {
    let run=|args:&[&str]|Command::new(env!("CARGO_BIN_EXE_oxieml")).args(args).output().unwrap();
    let term="E*(E*(x0,1),E*(0,1))";
    let layers=run(&["--route","real",term,"x0=0.25","--layers"]);
    assert!(layers.status.success(),"{:?}",layers.stderr);
    assert!(String::from_utf8_lossy(&layers.stdout).contains("Re-only gates: 3"));
    let a=run(&["--route","real",term,"x0=0.25","--layers","--format","json"]);
    let b=run(&["--route","real",term,"x0=0.25","--reference","--format","json"]);
    assert!(a.status.success() && b.status.success());
    assert_eq!(a.stdout,b.stdout);
}
