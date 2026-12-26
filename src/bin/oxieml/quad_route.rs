use super::{OutputFormat, strict_route::parse_bounded, write_output};
use num_complex::Complex64;
use oxieml::quadruplay::{ImaginaryMatch, QuadruplayPlan};
use std::path::PathBuf;

pub fn run(args: &[String], format: &OutputFormat, out: &Option<PathBuf>) -> Result<(), String> {
    let [_, x, y, z, rest @ ..] = args else {
        return Err("usage: oxieml --quad-route x y z [--then expression] [--match-imag target tolerance]".into());
    };
    if *format == OutputFormat::Latex {
        return Err("--quad-route supports pretty or json output".into());
    }
    let number = |s: &str| s.parse::<f64>().map_err(|_| format!("invalid coordinate: {s}"));
    let complex = |s: &str| {
        let (re, im) = s.split_once(',').unwrap_or((s, "0"));
        Ok::<_, String>(Complex64::new(number(re)?, number(im)?))
    };
    let mut continuation = None;
    let mut target = None;
    let mut it = rest.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--then" if continuation.is_none() => {
                let s = it.next().ok_or("--then requires an EML expression using x0")?;
                let tree = parse_bounded(s)?;
                if tree.num_vars() > 1 { return Err("--then allows only variable x0".into()); }
                continuation = Some(tree);
            }
            "--match-imag" if target.is_none() => {
                let t = it.next().ok_or("--match-imag requires target and tolerance")?;
                let tol = it.next().ok_or("--match-imag requires target and tolerance")?;
                target = Some((number(t)?, number(tol)?));
            }
            "--format" | "--output" => { it.next(); }
            _ => return Err(format!("unknown or duplicate --quad-route argument: {arg}")),
        }
    }
    let plan = QuadruplayPlan::new(complex(x)?, complex(y)?, continuation.as_ref())
        .map_err(|e| format!("{e:?}"))?;
    let z = complex(z)?;
    let (state, result) = if let Some((t, tol)) = target {
        match plan.match_imaginary(z, t, tol).map_err(|e| format!("{e:?}"))? {
            ImaginaryMatch::Hit(v) => ("hit", Some(v)),
            ImaginaryMatch::Miss => ("miss", None),
            ImaginaryMatch::Pruned => ("pruned", None),
        }
    } else {
        ("value", Some(plan.evaluate(z).map_err(|e| format!("{e:?}"))?))
    };
    let output = match (format, result) {
        (OutputFormat::Json, Some(v)) => format!("{{\"version\":1,\"status\":\"{state}\",\"re\":{},\"im\":{}}}\n", v.re, v.im),
        (OutputFormat::Json, None) => format!("{{\"version\":1,\"status\":\"{state}\"}}\n"),
        (_, Some(v)) => format!("{state}: {} {:+}i\n", v.re, v.im),
        (_, None) => format!("{state}\n"),
    };
    write_output(&output, out).map_err(|e| e.to_string())
}
