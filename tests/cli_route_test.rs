use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxieml"))
        .args(args).output().unwrap()
}

fn json(mode: &str, expression: &str, x: &str, y: &str, reference: bool) -> Output {
    let mut args = vec!["--route", mode, expression, x, y, "--format", "json"];
    if reference { args.push("--reference"); }
    run(&args)
}

#[test]
fn routed_binary_agrees_with_strict_reference() {
    let points = ["x1=-2,0", "x1=-2,-0", "x1=-2,0.0000001", "x1=-2,-0.0000001",
        "x1=0,0", "x1=2,3", "x1=1.79e308,1.79e308", "x1=5e-324,0"];
    for term in ["E*(x0,x1)", "E(E*(x0,x1),1)"] {
        for mode in ["real", "full", "imag", "norm2"] {
            for y in points {
                let a = json(mode, term, "x0=0.25,-0.125", y, false);
                let b = json(mode, term, "x0=0.25,-0.125", y, true);
                assert_eq!((a.status, a.stdout, a.stderr), (b.status, b.stdout, b.stderr), "{term} {mode} {y}");
            }
        }
    }
}

#[test]
fn strict_binary_keeps_branch_and_selects_real_shortcut() {
    let full = run(&["--route","full","E*(0,x0)","x0=-1,-0","--format","json"]);
    assert!(full.status.success(), "{:?}", full.stderr);
    assert_eq!(String::from_utf8_lossy(&full.stdout),
        format!("{{\"version\":1,\"re\":1,\"im\":{}}}\n", -std::f64::consts::PI));
    let real = run(&["--route","real","E*(0,x0)","x0=-1,-0"]);
    let reference = run(&["--route","real","E*(0,x0)","x0=-1,-0","--reference"]);
    assert!(real.status.success() && reference.status.success());
    assert!(String::from_utf8_lossy(&real.stdout).contains("Unit operations: 3"));
    assert!(String::from_utf8_lossy(&reference.stdout).contains("Unit operations: 5"));
}

#[test]
fn strict_binary_distinguishes_refusal_from_zero_and_rejects_bad_inputs() {
    let zero = run(&["--route","real","0","--format","json"]);
    assert!(zero.status.success());
    assert_eq!(zero.stdout, b"{\"version\":1,\"re\":0,\"im\":0}\n");
    for (args, reason) in [
        (vec!["--route","real","E*(0,x0)","x0=0,-0"], "LogZero"),
        (vec!["--route","real","E*(x0,1)","x0=1000"], "NonFinite"),
        (vec!["--route","real","E*(0,x0)","x0=NaN"], "NonFinite"),
        (vec!["--route","real","x2"], "MissingVariable(2)"),
        (vec!["--route","real","x0","x0=one"], "invalid coordinate"),
        (vec!["--route","real","x0","x0=1","x0=2"], "duplicate binding"),
        (vec!["--route","real","x18446744073709551615"], "variable index"),
    ] {
        let result = run(&args);
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains(reason), "{args:?} {:?}", result.stderr);
    }
    let deep = format!("{}1{}", "E(1,".repeat(128), ")".repeat(128));
    assert!(!run(&["--route","real",&deep]).status.success());
}

#[test]
fn legacy_cli_keeps_its_output_contract() {
    let legacy = run(&["E(1,1)","--format","json"]);
    assert!(legacy.status.success(), "{:?}", legacy.stderr);
    let output = String::from_utf8_lossy(&legacy.stdout);
    assert!(output.contains("\"result\":2.71828"));
    assert!(output.contains("\"pretty\":"));
}
