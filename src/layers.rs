//! Backward propagation of observation requirements through strict EML/MIXTE trees.

use crate::route::{Observation, RouteError, log_magnitude, principal_log};
use crate::tree::{EmlNode, EmlTree};
use num_complex::Complex64 as C;

#[derive(Clone, Copy)]
enum Node {
    Constant(f64),
    Variable(usize),
    Gate { left: usize, right: usize, mirror: bool },
}

#[derive(Clone, Copy, Default)]
struct Facts {
    real: bool,
    positive_real: bool,
}

/// Counters for the work actually selected by a layered evaluation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayerTrace {
    /// Gates whose output needed both coordinates.
    pub full_gates: usize,
    /// Gates whose output only needed Re.
    pub real_gates: usize,
    /// Exponentials whose input was established to be real.
    pub scalar_exp: usize,
    /// Logarithms that did not have to compute an angle.
    pub magnitude_only_log: usize,
    /// Right-input reflections omitted because the angle was not needed.
    pub skipped_mirrors: usize,
}

/// Opt-in evaluator for the original tree; no algebraic lowering is involved.
pub struct LayerPlan {
    nodes: Vec<Node>,
}

fn finite(z: C) -> Result<C, RouteError> {
    if z.re.is_finite() && z.im.is_finite() { Ok(z) } else { Err(RouteError::NonFinite) }
}

impl LayerPlan {
    /// Compile a bounded strict EML/EML★ tree, retaining the original evaluation order.
    pub fn from_tree(term: &EmlTree) -> Result<Self, RouteError> {
        fn visit(node: &EmlNode, nodes: &mut Vec<Node>, depth: usize) -> Result<usize, RouteError> {
            if depth == 0 { return Err(RouteError::DepthBudget); }
            let entry = match node {
                EmlNode::One => Node::Constant(1.0),
                EmlNode::Zero => Node::Constant(0.0),
                EmlNode::Var(i) => Node::Variable(*i),
                EmlNode::Eml { left, right } | EmlNode::EmlStar { left, right } => Node::Gate {
                    left: visit(left, nodes, depth - 1)?,
                    right: visit(right, nodes, depth - 1)?,
                    mirror: matches!(node, EmlNode::EmlStar { .. }),
                },
            };
            let index = nodes.len();
            if index >= 16_384 { return Err(RouteError::NodeBudget); }
            nodes.push(entry);
            Ok(index)
        }

        let mut nodes = Vec::new();
        visit(&term.root, &mut nodes, 128)?;
        Ok(Self { nodes })
    }

    /// Evaluate with backward requirements and conservative, per-run real facts.
    /// The facts never authorize an invalid input or replace a strict refusal.
    pub fn evaluate(&self, inputs: &[C], observation: Observation) -> Result<(C, LayerTrace), RouteError> {
        let facts_of = |v: C| {
            let real = v.im == 0.0 && v.re.is_finite();
            Facts { real, positive_real: real && v.re > 0.0 }
        };
        let mut facts: Vec<Facts> = Vec::with_capacity(self.nodes.len());
        for &entry in &self.nodes {
            facts.push(match entry {
                Node::Constant(c) => facts_of(C::new(c, 0.0)),
                Node::Variable(i) => inputs.get(i).copied().map(facts_of).unwrap_or_default(),
                Node::Gate { left, right, .. } => Facts {
                    real: facts[left].real && facts[right].positive_real,
                    // We deliberately do not infer positivity from a gate.
                    positive_real: false,
                },
            });
        }
        let root = self.nodes.len() - 1;
        let mut eval = Eval { nodes: &self.nodes, inputs, facts: &facts, trace: LayerTrace::default() };
        let value = match observation {
            Observation::Full => eval.full(root)?,
            Observation::Real => C::new(eval.real(root)?, 0.0),
            Observation::Imaginary => C::new(eval.full(root)?.im, 0.0),
            Observation::SquaredModulus if facts[root].real => {
                let r = eval.real(root)?;
                finite(C::new(r * r, 0.0))?
            }
            Observation::SquaredModulus => finite(C::new(eval.full(root)?.norm_sqr(), 0.0))?,
        };
        Ok((value, eval.trace))
    }
}

struct Eval<'a> {
    nodes: &'a [Node],
    inputs: &'a [C],
    facts: &'a [Facts],
    trace: LayerTrace,
}

impl Eval<'_> {
    fn full(&mut self, i: usize) -> Result<C, RouteError> {
        match self.nodes[i] {
            Node::Constant(c) => Ok(C::new(c, 0.0)),
            Node::Variable(v) => finite(*self.inputs.get(v).ok_or(RouteError::MissingVariable(v))?),
            Node::Gate { left, right, mirror } => {
                self.trace.full_gates += 1;
                // The original strict route evaluates and checks exp before Log.
                let a = finite(self.full(left)?.exp())?;
                let b = self.full(right)?;
                finite(a - principal_log(if mirror { b.conj() } else { b })?)
            }
        }
    }

    fn real(&mut self, i: usize) -> Result<f64, RouteError> {
        let Node::Gate { left, right, mirror } = self.nodes[i] else {
            return Ok(self.full(i)?.re);
        };
        self.trace.real_gates += 1;
        let a = if self.facts[left].real {
            self.trace.scalar_exp += 1;
            finite(C::new(self.real(left)?.exp(), 0.0))?.re
        } else {
            // An unproved real input is never projected before exp.
            finite(self.full(left)?.exp())?.re
        };
        let b = if self.facts[right].real {
            C::new(self.real(right)?, 0.0)
        } else {
            self.full(right)?
        };
        if mirror { self.trace.skipped_mirrors += 1; }
        self.trace.magnitude_only_log += 1;
        // The reference checks both parts of the subtraction for finiteness.
        // Its imaginary part cannot overflow: the already finite exp ordinate
        // changes by at most pi, much less than half an ulp at f64::MAX.
        Ok(finite(C::new(a - log_magnitude(b)?, 0.0))?.re)
    }
}
