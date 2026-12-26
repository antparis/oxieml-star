"""Regression tests for the Python judges (verify_exact, translate_formula, judge_v2).

Run: python3 test_judge_regressions.py   (exit 1 on failure)"""
import cmath

import sympy as sp

import judge_v2
import translate_formula
import verify_exact

CASES = {
    "my_conj(1j*x0) + 1j*my_conj(x0)": ("holomorphic", lambda w: 0),
    "my_conj(my_conj(x0)**2 + 1j)": ("holomorphic", lambda w: w**2 - 1j),
    "my_real(1j*x0)": ("anti-holomorphic", lambda w: complex(-w.imag)),
    "my_imag((1+2j)*x0)": ("anti-holomorphic", lambda w: ((1 + 2j) * w).imag),
    "my_abs2(x0 + 1j)": ("anti-holomorphic", lambda w: abs(w + 1j) ** 2),
    "emlstar(x0, (0.5+1j)*x0)": (
        "anti-holomorphic", lambda w: cmath.exp(w) - cmath.log(((0.5 + 1j) * w).conjugate())),
}


def value(expr, w):
    subs = {}
    for symbol in expr.free_symbols:
        subs[symbol] = w if symbol.name == "z" else w.conjugate()
    return complex(sp.N(expr.subs(subs)))


def test_conjugation_reaches_the_constants():
    w = 0.7 + 0.3j
    for text, (kind, truth) in CASES.items():
        verdict, expr = verify_exact.certify(text)[:2]
        assert verdict == kind, (text, verdict)
        assert abs(value(expr, w) - truth(w)) < 1e-9, text
        assert abs(value(translate_formula.parse_formula(text), w) - truth(w)) < 1e-9, text


def test_high_modes_do_not_fold_onto_negative_ones():
    z, zbar = judge_v2.z, judge_v2.zbar
    expr = z**255 + z**254 * zbar**2
    assert judge_v2.certify_genuine(expr, radii=(0.99, 1.01))[0] != "GENUINE"
    assert judge_v2.certify_genuine(z**2 + zbar, radii=(2.4, 0.3))[0] == "GENUINE"


if __name__ == "__main__":
    for name, test in sorted(globals().items()):
        if name.startswith("test_"):
            test()
            print("ok ", name)
