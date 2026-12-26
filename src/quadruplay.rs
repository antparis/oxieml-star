//! Quadruplay's proposed third arm: E3(x,y,z) = EML(x,y) + Re(z) * Im(z).
//!
//! OxiEML's experimental addition is the conservative search guard, not the
//! third-arm formula. This module is separate from the binary EML/EML★ grammar.

use crate::route::{Observation, RouteError, RoutePlan};
use crate::tree::{EmlNode, EmlTree};
use num_complex::Complex64;

type C = Complex64;

/// Failure in a strict Quadruplay calculation or search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuadruplayError {
    /// The base or continuation could not be calculated in strict MIXTE mode.
    Route(RouteError),
    /// A target or tolerance was not finite, or the tolerance was negative.
    BadTarget,
}

impl From<RouteError> for QuadruplayError {
    fn from(e: RouteError) -> Self { Self::Route(e) }
}

/// Result of comparing the final imaginary coordinate against a target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImaginaryMatch {
    /// The candidate was a match after full evaluation.
    Hit(C),
    /// The candidate was fully evaluated and did not match.
    Miss,
    /// The candidate cannot match and evaluation of the arm was unnecessary.
    Pruned,
}

/// Prepared strict E3 for repeated third-arm inputs at fixed x and y.
///
/// An optional EML/EML★ tree consumes the E3 result as x0. Any
/// non-identity continuation disables prefiltering in this implementation.
pub struct QuadruplayPlan {
    base: C,
    continuation: Option<RoutePlan>,
}

impl QuadruplayPlan {
    /// Calculate the strict base once and prepare the optional continuation.
    pub fn new(x: C, y: C, continuation: Option<&EmlTree>) -> Result<Self, QuadruplayError> {
        let term = EmlTree::eml(&EmlTree::var(0), &EmlTree::var(1));
        let base = RoutePlan::from_tree_mixed_strict(&term, Observation::Full)?.evaluate(&[x, y])?;
        let continuation = continuation
            .filter(|tree| !matches!(tree.root.as_ref(), EmlNode::Var(0)))
            .map(|tree| RoutePlan::from_tree_mixed_strict(tree, Observation::Full))
            .transpose()?;
        Ok(Self { base, continuation })
    }

    /// Compute the full result without pruning. A refusal is never a miss.
    pub fn evaluate(&self, z: C) -> Result<C, QuadruplayError> {
        if !z.re.is_finite() || !z.im.is_finite() {
            return Err(RouteError::NonFinite.into());
        }
        let arm = z.re * z.im;
        let re = self.base.re + arm;
        if !arm.is_finite() || !re.is_finite() {
            return Err(RouteError::NonFinite.into());
        }
        let result = C::new(re, self.base.im);
        match &self.continuation {
            Some(plan) => Ok(plan.evaluate(&[result])?),
            None => Ok(result),
        }
    }

    /// Test the final imaginary coordinate; false pruning is forbidden.
    ///
    /// For an identity continuation, E3's imaginary coordinate equals the
    /// base's. The conservative magnitude limits also guarantee that neither
    /// the skipped product nor the skipped sum could overflow. Other inputs
    /// and continuations take the full route, preserving strict refusals.
    pub fn match_imaginary(
        &self, z: C, target: f64, tolerance: f64,
    ) -> Result<ImaginaryMatch, QuadruplayError> {
        if !target.is_finite() || !tolerance.is_finite() || tolerance < 0.0 {
            return Err(QuadruplayError::BadTarget);
        }
        let matches = |im: f64| (im - target).abs() <= tolerance;
        if self.continuation.is_none()
            && self.base.re.abs() <= 1e300
            && z.re.abs() <= 1e150
            && z.im.abs() <= 1e150
            && !matches(self.base.im)
        {
            return Ok(ImaginaryMatch::Pruned);
        }
        let result = self.evaluate(z)?;
        Ok(if matches(result.im) { ImaginaryMatch::Hit(result) } else { ImaginaryMatch::Miss })
    }
}
