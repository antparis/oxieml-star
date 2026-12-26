//! Opt-in routing for observations of MIXTE EML★ lowered expressions.
//!
//! This module does not change lowering, real evaluation, or existing constructors.
//! It interprets a supported subset with strict principal-log semantics. An input
//! produced by lowering should only be used here if that lowering is independently
//! known to preserve the original expression's domain and complex branch.

use crate::LoweredOp;
use crate::tree::{EmlNode, EmlTree};
use num_complex::Complex64;
use std::f64::consts::PI;

/// What must remain observable from the expression.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Observation {
    /// Preserve both coordinates.
    Full,
    /// Preserve the real coordinate only.
    Real,
    /// Preserve the imaginary coordinate only.
    Imaginary,
    /// Preserve the squared modulus.
    SquaredModulus,
}

/// Refusal reasons, distinct from a successful zero result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteError {
    /// An input index was not supplied.
    MissingVariable(usize),
    /// An operation is outside this pilot's supported set.
    Unsupported,
    /// Inputs or an intermediate result were not finite.
    NonFinite,
    /// Strict principal logarithm at zero was attempted.
    LogZero,
    /// A bounded tree depth was exceeded before planning.
    DepthBudget,
    /// A bounded expanded tree size was exceeded before planning.
    NodeBudget,
}

/// The rewrite used by the planner; every rewrite keeps its input evaluated.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rule {
    /// Applying two mirrors cancels.
    DoubleMirror,
    /// Reflection does not change the real coordinate.
    RealIgnoresMirror,
    /// Reflection reverses the imaginary coordinate.
    ImaginaryFlipsMirror,
    /// Reflection preserves the squared modulus.
    NormIgnoresMirror,
    /// Re(Log(z)) is log of the modulus with the same zero refusal.
    LogMagnitudeOnly,
    /// A gate's real output needs the right operand's magnitude, not its angle.
    GateRealMagnitude,
}

#[derive(Clone, Debug)]
enum Expr {
    Constant(f64),
    Var(usize),
    Add(Box<Self>,Box<Self>),
    Sub(Box<Self>,Box<Self>),
    Mul(Box<Self>,Box<Self>),
    Neg(Box<Self>),
    Exp(Box<Self>),
    Ln(Box<Self>),
    Conj(Box<Self>),
    Re(Box<Self>),
    Im(Box<Self>),
    Norm(Box<Self>),
    LogMagnitude(Box<Self>),
    RealSubLogMagnitude(Box<Self>, Box<Self>),
}

impl Expr {
    fn from_lowered(x: &LoweredOp, depth: usize) -> Result<Self, RouteError> {
        if depth==0 { return Err(RouteError::DepthBudget); }
        let b=|t:&LoweredOp| Self::from_lowered(t,depth-1).map(Box::new);
        Ok(match x {
            LoweredOp::Const(v)=>Self::Constant(*v),
            LoweredOp::Var(v)=>Self::Var(*v),
            LoweredOp::Add(a,c)=>Self::Add(b(a)?,b(c)?),
            LoweredOp::Sub(a,c)=>Self::Sub(b(a)?,b(c)?),
            LoweredOp::Mul(a,c)=>Self::Mul(b(a)?,b(c)?),
            LoweredOp::Neg(a)=>Self::Neg(b(a)?),
            LoweredOp::Exp(a)=>Self::Exp(b(a)?),
            LoweredOp::Ln(a)=>Self::Ln(b(a)?),
            LoweredOp::Conj(a)=>Self::Conj(b(a)?),
            _=>return Err(RouteError::Unsupported),
        })
    }

    fn from_tree(x: &EmlNode, depth: usize, remaining: &mut usize) -> Result<Self, RouteError> {
        if depth == 0 { return Err(RouteError::DepthBudget); }
        *remaining = remaining.checked_sub(1).ok_or(RouteError::NodeBudget)?;
        Ok(match x {
            EmlNode::One => Self::Constant(1.0),
            EmlNode::Zero => Self::Constant(0.0),
            EmlNode::Var(i) => Self::Var(*i),
            EmlNode::Eml { left, right } | EmlNode::EmlStar { left, right } => {
                let left = Self::from_tree(left, depth - 1, remaining)?;
                let right = Self::from_tree(right, depth - 1, remaining)?;
                let right = if matches!(x, EmlNode::EmlStar { .. }) {
                    Self::Conj(Box::new(right))
                } else { right };
                Self::Sub(Box::new(Self::Exp(Box::new(left))), Box::new(Self::Ln(Box::new(right))))
            }
        })
    }

    fn cost(&self)->usize {
        match self {
            Self::Constant(_) | Self::Var(_)=>0,
            Self::RealSubLogMagnitude(a,b)=>2+a.cost()+b.cost(),
            Self::Add(a,b) | Self::Sub(a,b) | Self::Mul(a,b)=>1+a.cost()+b.cost(),
            Self::Neg(a) | Self::Exp(a) | Self::Ln(a) | Self::Conj(a)
            | Self::Re(a) | Self::Im(a) | Self::Norm(a) | Self::LogMagnitude(a)=>1+a.cost(),
        }
    }

    fn optimize(self, rules:&mut Vec<Rule>)->Self {
        let rec=|a:Box<Self>, rules:&mut Vec<Rule>| Box::new((*a).optimize(rules));
        match self {
            Self::Conj(a)=>match *rec(a,rules) {
                Self::Conj(b)=>{ rules.push(Rule::DoubleMirror); *b }
                b=>Self::Conj(Box::new(b)),
            },
            Self::Re(a)=>match *rec(a,rules) {
                Self::Conj(b)=>{ rules.push(Rule::RealIgnoresMirror); Self::Re(b).optimize(rules) }
                Self::Ln(b)=>{ rules.push(Rule::LogMagnitudeOnly); Self::LogMagnitude(b) }
                Self::Sub(left, right) if matches!(right.as_ref(), Self::Ln(_)) => {
                    let Self::Ln(arg) = *right else { unreachable!() };
                    let arg = if let Self::Conj(arg) = *arg {
                        rules.push(Rule::RealIgnoresMirror);
                        arg
                    } else { arg };
                    // The discarded log ordinate is bounded by pi. Subtracting it
                    // from any finite f64 ordinate cannot create an overflow.
                    rules.push(Rule::GateRealMagnitude);
                    Self::RealSubLogMagnitude(left, arg)
                }
                b=>Self::Re(Box::new(b)),
            },
            Self::Im(a)=>match *rec(a,rules) {
                Self::Conj(b)=>{ rules.push(Rule::ImaginaryFlipsMirror); Self::Neg(Box::new(Self::Im(b))) }
                b=>Self::Im(Box::new(b)),
            },
            Self::Norm(a)=>match *rec(a,rules) {
                Self::Conj(b)=>{ rules.push(Rule::NormIgnoresMirror); Self::Norm(b) }
                b=>Self::Norm(Box::new(b)),
            },
            Self::Add(a,b)=>Self::Add(rec(a,rules),rec(b,rules)),
            Self::Sub(a,b)=>Self::Sub(rec(a,rules),rec(b,rules)),
            Self::Mul(a,b)=>Self::Mul(rec(a,rules),rec(b,rules)),
            Self::Neg(a)=>Self::Neg(rec(a,rules)),
            Self::Exp(a)=>Self::Exp(rec(a,rules)),
            Self::Ln(a)=>Self::Ln(rec(a,rules)),
            Self::LogMagnitude(a)=>Self::LogMagnitude(rec(a,rules)),
            x=>x,
        }
    }

    fn eval(&self, inputs:&[Complex64])->Result<Complex64,RouteError>{
        fn r(x:f64)->Complex64 { Complex64::new(x,0.0) }
        let y=match self {
            Self::Constant(x)=>r(*x),
            Self::Var(i)=>*inputs.get(*i).ok_or(RouteError::MissingVariable(*i))?,
            Self::Add(a,b)=>a.eval(inputs)?+b.eval(inputs)?,
            Self::Sub(a,b)=>a.eval(inputs)?-b.eval(inputs)?,
            Self::Mul(a,b)=>a.eval(inputs)?*b.eval(inputs)?,
            Self::Neg(a)=>-a.eval(inputs)?,
            Self::Exp(a)=>a.eval(inputs)?.exp(),
            Self::Ln(a)=>principal_log(a.eval(inputs)?)?,
            Self::Conj(a)=>a.eval(inputs)?.conj(),
            Self::Re(a)=>r(a.eval(inputs)?.re),
            Self::Im(a)=>r(a.eval(inputs)?.im),
            Self::Norm(a)=>r(a.eval(inputs)?.norm_sqr()),
            Self::LogMagnitude(a)=>r(log_magnitude(a.eval(inputs)?)?),
            Self::RealSubLogMagnitude(a,b)=>r(a.eval(inputs)?.re-log_magnitude(b.eval(inputs)?)?),
        };
        if y.re.is_finite() && y.im.is_finite(){Ok(y)}else{Err(RouteError::NonFinite)}
    }
}

/// A plan for a lowered tree, with a record of the rules it used.
#[derive(Clone, Debug)]
pub struct RoutePlan {
    original: Expr,
    selected: Expr,
    rules: Vec<Rule>,
}

impl RoutePlan {
    /// Plan only under the explicit MIXTE, strict, principal-log contract.
    /// The caller must not pass a lowered tree whose domain or branch is unverified.
    pub fn from_lowered_mixed_strict(term:&LoweredOp, observation:Observation)->Result<Self,RouteError>{
        Ok(Self::plan(Expr::from_lowered(term,128)?, observation))
    }
    /// Plan directly from the original tree, without algebraic lowering or simplification.
    /// Uses strict finite MIXTE semantics, not the legacy clamped evaluator.
    pub fn from_tree_mixed_strict(term: &EmlTree, observation: Observation) -> Result<Self, RouteError> {
        let mut budget = 16_384;
        Ok(Self::plan(Expr::from_tree(&term.root, 128, &mut budget)?, observation))
    }
    fn plan(expr: Expr, observation: Observation) -> Self {
        let original=match observation {
            Observation::Full=>expr,
            Observation::Real=>Expr::Re(Box::new(expr)),
            Observation::Imaginary=>Expr::Im(Box::new(expr)),
            Observation::SquaredModulus=>Expr::Norm(Box::new(expr)),
        };
        let mut rules=Vec::new();
        let selected=original.clone().optimize(&mut rules);
        Self{original,selected,rules}
    }
    /// Evaluate the selected plan. Refusals are explicit.
    pub fn evaluate(&self,inputs:&[Complex64])->Result<Complex64,RouteError>{self.selected.eval(inputs)}
    /// Evaluate without the router under the same contract for comparison.
    pub fn evaluate_reference(&self,inputs:&[Complex64])->Result<Complex64,RouteError>{self.original.eval(inputs)}
    /// The ordered list of applied rewrites, not a proof of global optimality.
    pub fn rules(&self)->&[Rule]{&self.rules}
    /// Unit-operation counts (original, selected), not elapsed time.
    pub fn costs(&self)->(usize,usize){(self.original.cost(),self.selected.cost())}
}

pub(crate) fn log_magnitude(z: Complex64)->Result<f64,RouteError>{
    if !z.re.is_finite() || !z.im.is_finite(){return Err(RouteError::NonFinite)}
    let (a,b)=(z.re.abs(),z.im.abs());
    let scale=a.max(b);
    if scale==0.0{return Err(RouteError::LogZero)}
    // No raw squaring of extreme coordinates, and no modulus overflow.
    let r=a.min(b)/scale;
    Ok(scale.ln()+0.5*(r*r).ln_1p())
}

/// Strict principal logarithm with argument in (-π,π], even for signed zero.
pub fn principal_log(z:Complex64)->Result<Complex64,RouteError>{
    let mag=log_magnitude(z)?;
    let angle=if z.im==0.0 && z.re<0.0 {PI}else{z.im.atan2(z.re)};
    Ok(Complex64::new(mag,angle))
}

/// Result of comparing Log(conj(z)) and conj(Log(z)) in the strict evaluator.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MirrorLogContract {
    /// Equal for this represented input and branch convention.
    Equal,
    /// Imaginary parts are +pi and -pi on the negative real axis.
    BranchCut,
    /// Both operations refuse zero.
    BothRefuseZero,
}

/// Classify the interchange before a caller is allowed to apply it.
pub fn mirror_log_contract(z: Complex64) -> Result<MirrorLogContract, RouteError> {
    match principal_log(z) {
        Err(RouteError::LogZero) => Ok(MirrorLogContract::BothRefuseZero),
        Err(e) => Err(e),
        Ok(_) if z.im == 0.0 && z.re < 0.0 => Ok(MirrorLogContract::BranchCut),
        Ok(_) => Ok(MirrorLogContract::Equal),
    }
}

/// Conservative eligibility for the historical short mirror, not its evaluator.
/// Values on or extremely near either boundary use the complete mirror.
pub fn historical_short_mirror_eligible(imaginary:f64)->bool{
    imaginary.is_finite() && imaginary.abs() < PI-4.0*f64::EPSILON
}

/// Exact wrap integer k in Log(z)+Log(w)-Log(z*w)=2πik for Gaussian integers.
/// None means a zero operand or a checked i128 overflow; do not rewrite.
pub fn gaussian_log_product_wrap(z:(i64,i64),w:(i64,i64))->Option<i8>{
    fn sign((a,b):(i128,i128))->Option<i8>{
        if a==0 && b==0 {None}
        else if b<0 {Some(-1)}
        else if b>0||a<0{Some(1)}
        else{Some(0)}
    }
    let ((a,b),(c,d))=((i128::from(z.0),i128::from(z.1)),(i128::from(w.0),i128::from(w.1)));
    let (s,t)=(sign((a,b))?,sign((c,d))?);
    let p=sign(((a*c).checked_sub(b*d)?,(a*d).checked_add(b*c)?))?;
    Some(if s==1 && t==1 && p<=0{1}else if s== -1 && t== -1 && p>=0{-1}else{0})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mirror_log_contract_matches_existing_strict_evaluator() {
        for re in [-3.0, -1.0, -0.0, 0.0, 1.0, 3.0] {
            for im in [-1.0, -1e-12, -0.0, 0.0, 1e-12, 1.0] {
                let z = Complex64::new(re, im);
                let actual = mirror_log_contract(z).unwrap();
                let left = principal_log(z.conj());
                let right = principal_log(z).map(|w| w.conj());
                match actual {
                    MirrorLogContract::Equal => assert_eq!(left.unwrap(), right.unwrap()),
                    MirrorLogContract::BranchCut => {
                        assert_eq!(left.unwrap().im, PI);
                        assert_eq!(right.unwrap().im, -PI);
                    },
                    MirrorLogContract::BothRefuseZero => {
                        assert_eq!(left, Err(RouteError::LogZero));
                        assert_eq!(right, Err(RouteError::LogZero));
                    },
                }
            }
        }
        assert_eq!(mirror_log_contract(Complex64::new(f64::INFINITY, 0.0)), Err(RouteError::NonFinite));
    }

    fn x()->Box<LoweredOp>{Box::new(LoweredOp::Var(0))}
    fn p(term:&LoweredOp, obs:Observation)->RoutePlan{
        RoutePlan::from_lowered_mixed_strict(term,obs).unwrap()
    }
    #[test]
    fn keeps_or_drops_mirror_according_to_observation(){
        let term=LoweredOp::Conj(x());
        let full=p(&term,Observation::Full);
        let real=p(&term,Observation::Real);
        let im=p(&term,Observation::Imaginary);
        let norm=p(&term,Observation::SquaredModulus);
        let input=[Complex64::new(2.0,3.0)];
        assert_eq!(full.evaluate(&input),Ok(Complex64::new(2.0,-3.0)));
        assert_eq!(real.evaluate(&input),Ok(Complex64::new(2.0,0.0)));
        assert_eq!(im.evaluate(&input),Ok(Complex64::new(-3.0,0.0)));
        assert_eq!(norm.evaluate(&input),Ok(Complex64::new(13.0,0.0)));
        assert_eq!(real.costs(),(2,1));
        assert_eq!(norm.costs(),(2,1));
    }
    #[test]
    fn projection_keeps_log_refusals_and_extreme_moduli(){
        let term=LoweredOp::Ln(Box::new(LoweredOp::Conj(x())));
        let real=p(&term,Observation::Real);
        assert!(real.rules().contains(&Rule::LogMagnitudeOnly));
        assert_eq!(real.evaluate(&[Complex64::new(0.0,0.0)]),Err(RouteError::LogZero));
        assert_eq!(real.evaluate(&[Complex64::new(f64::NAN,0.0)]),Err(RouteError::NonFinite));
        for z in [Complex64::new(-2.0,-0.0),Complex64::new(0.0,1e-300),Complex64::new(1e308,1e308)] {
            let got=real.evaluate(&[z]).unwrap();
            assert!(got.re.is_finite());
            assert_eq!(Ok(got),real.evaluate_reference(&[z]));
        }
    }
    #[test]
    fn principal_cut_and_legacy_band_are_explicit(){
        assert_eq!(principal_log(Complex64::new(-2.0,-0.0)).unwrap().im,PI);
        assert_eq!(principal_log(Complex64::new(-2.0,0.0)).unwrap().im,PI);
        assert!(principal_log(Complex64::new(-2.0,-1e-12)).unwrap().im.is_sign_negative());
        assert!(!historical_short_mirror_eligible(PI));
        assert!(!historical_short_mirror_eligible(-PI));
        assert!(!historical_short_mirror_eligible(7.0));
        assert!(historical_short_mirror_eligible(0.5));
    }
    #[test]
    fn phase_guard_for_joint_variations(){
        assert_eq!(gaussian_log_product_wrap((-1,0),(-1,0)),Some(1));
        assert_eq!(gaussian_log_product_wrap((-1,0),(-1,-1)),Some(0));
        assert_eq!(gaussian_log_product_wrap((-1,-1),(-1,0)),Some(0));
        assert_eq!(gaussian_log_product_wrap((-1,-1),(-1,-1)),Some(-1));
        assert_eq!(gaussian_log_product_wrap((0,-1),(0,-1)),Some(-1));
        assert_eq!(gaussian_log_product_wrap((0,0),(1,0)),None);
        assert_eq!(gaussian_log_product_wrap((i64::MIN,i64::MIN),(i64::MIN,i64::MIN)),None);
    }
    #[test]
    fn numeric_agreement_and_domain_over_a_grid(){
        let t=LoweredOp::Ln(Box::new(LoweredOp::Conj(x())));
        for obs in [Observation::Full,Observation::Real,Observation::Imaginary,Observation::SquaredModulus]{
            let plan=p(&t,obs);
            for a in -25..=25{for b in -25..=25{
                let z=Complex64::new(f64::from(a),f64::from(b));
                assert_eq!(plan.evaluate(&[z]),plan.evaluate_reference(&[z]));
            }}
        }
        let unsupported=LoweredOp::Div(x(),x());
        assert!(matches!(RoutePlan::from_lowered_mixed_strict(&unsupported,Observation::Full),Err(RouteError::Unsupported)));
    }
}
