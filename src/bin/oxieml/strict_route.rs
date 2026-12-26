use super::{OutputFormat, write_output};
use num_complex::Complex64;
use oxieml::{Observation, RoutePlan, layers::LayerPlan, parser::parse};
use std::path::PathBuf;

pub fn run(args: &[String], format: &OutputFormat, out: &Option<PathBuf>) -> Result<(), String> {
    let bad_usage = "usage: oxieml --route <full|real|imag|norm2> <expression> [x0=re,im] [--reference]";
    let [flag, mode, expression, rest @ ..] = args else { return Err(bad_usage.into()); };
    if flag != "--route" { return Err(bad_usage.into()); }
    let observation = match mode.as_str() {
        "full" => Observation::Full, "real" => Observation::Real,
        "imag" => Observation::Imaginary, "norm2" => Observation::SquaredModulus,
        _ => return Err(bad_usage.into()),
    };
    if *format == OutputFormat::Latex { return Err("--route supports pretty or json output".into()); }
    let tree = parse_bounded(expression)?;
    let mut bindings = vec![None; tree.num_vars()];
    let mut reference = false;
    let mut layered = false;
    let mut it = rest.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--reference" => reference = true,
            "--layers" => layered = true,
            "--format" | "--output" => { it.next(); }
            _ => {
                let (name, value) = arg.split_once('=').ok_or_else(|| format!("unknown --route argument: {arg}"))?;
                let index = name.strip_prefix('x').and_then(|i| i.parse::<usize>().ok())
                    .ok_or_else(|| format!("invalid variable binding: {name}"))?;
                let slot = bindings.get_mut(index).ok_or_else(|| format!("unreferenced binding: {name}"))?;
                if slot.is_some() { return Err(format!("duplicate binding: {name}")); }
                let (re, im) = value.split_once(',').unwrap_or((value,"0"));
                let component = |s: &str| s.parse::<f64>().map_err(|_| format!("invalid coordinate for {name}: {s}"));
                *slot = Some(Complex64::new(component(re)?, component(im)?));
            }
        }
    }
    for node in tree.iter_postorder() {
        if let oxieml::tree::EmlNode::Var(i) = node {
            if bindings[*i].is_none() { return Err(format!("MissingVariable({i})")); }
        }
    }
    let values: Vec<_> = bindings.into_iter().map(|x| x.unwrap_or_default()).collect();
    if layered && reference { return Err("--layers and --reference are separate modes".into()); }
    let (result, details) = if layered {
        let plan = LayerPlan::from_tree(&tree).map_err(|e| format!("{e:?}"))?;
        let (value, trace) = plan.evaluate(&values, observation).map_err(|e| format!("{e:?}"))?;
        (value, format!("Full gates: {}; Re-only gates: {}; scalar exp: {}; magnitude-only log: {}; mirrors skipped: {}\n",
            trace.full_gates, trace.real_gates, trace.scalar_exp, trace.magnitude_only_log, trace.skipped_mirrors))
    } else {
        let plan = RoutePlan::from_tree_mixed_strict(&tree, observation).map_err(|e| format!("{e:?}"))?;
        let result = if reference { plan.evaluate_reference(&values) } else { plan.evaluate(&values) }
            .map_err(|e| format!("{e:?}"))?;
        let (original, selected) = plan.costs();
        (result, format!("Unit operations: {}\n", if reference { original } else { selected }))
    };
    let content = match format {
        OutputFormat::Json => format!("{{\"version\":1,\"re\":{},\"im\":{}}}\n", result.re, result.im),
        _ => format!("Result: {} {:+}i\n{details}", result.re, result.im),
    };
    write_output(&content, out).map_err(|e| e.to_string())
}

pub(super) fn parse_bounded(expression: &str) -> Result<oxieml::tree::EmlTree, String> {
    if !expression.is_ascii() || expression.len() > 65_536 {
        return Err("--route requires an ASCII expression of at most 65536 bytes".into());
    }
    let mut depth = 0i32;
    for byte in expression.bytes() {
        match byte { b'(' => depth += 1, b')' => depth -= 1, _ => {} }
        if !(0..128).contains(&depth) { return Err("unbalanced parentheses or route depth budget".into()); }
    }
    // Guard the parser's variable metadata before it computes index + 1.
    for segment in expression.split('x').skip(1) {
        let len = segment.bytes().take_while(u8::is_ascii_digit).count();
        if len != 0 && !matches!(segment[..len].parse::<usize>(), Ok(0..=4095)) {
            return Err("variable index outside x0..x4095".into());
        }
    }
    parse(expression).map_err(|e| e.to_string())
}
