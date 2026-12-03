use std::ops::{Add, Div, Mul, Neg, Sub};

/// Value with first and second derivatives in one direction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Jet {
    pub(crate) v: f64,
    pub(crate) d: f64,
    pub(crate) dd: f64,
}

impl Jet {
    pub(crate) const fn constant(v: f64) -> Self {
        Self { v, d: 0.0, dd: 0.0 }
    }

    pub(crate) const fn variable(v: f64) -> Self {
        Self { v, d: 1.0, dd: 0.0 }
    }

    pub(crate) fn ln(self) -> Self {
        self.logarithm(self.v.ln(), self.v)
    }

    pub(crate) fn ln_1p(self) -> Self {
        self.logarithm(self.v.ln_1p(), 1.0 + self.v)
    }

    fn logarithm(self, value: f64, denominator: f64) -> Self {
        let d = self.d / denominator;
        Self {
            v: value,
            d,
            dd: self.dd / denominator - d * d,
        }
    }

    pub(crate) fn sqrt(self) -> Self {
        let root = self.v.sqrt();
        let d = self.d / (2.0 * root);
        Self {
            v: root,
            d,
            dd: (self.dd - 2.0 * d * d) / (2.0 * root),
        }
    }

    pub(crate) fn exp(self) -> Self {
        let e = self.v.exp();
        Self {
            v: e,
            d: e * self.d,
            dd: e * (self.dd + self.d * self.d),
        }
    }

    /// Real power of a strictly positive value.
    pub(crate) fn powf(self, exponent: f64) -> Self {
        let value = self.v.powf(exponent);
        let scaled_first = self.d / self.v;
        Self {
            v: value,
            d: value * exponent * scaled_first,
            dd: value
                * exponent
                * (self.dd / self.v + (exponent - 1.0) * scaled_first * scaled_first),
        }
    }
}

impl Add for Jet {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self {
            v: self.v + o.v,
            d: self.d + o.d,
            dd: self.dd + o.dd,
        }
    }
}
impl Sub for Jet {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self {
            v: self.v - o.v,
            d: self.d - o.d,
            dd: self.dd - o.dd,
        }
    }
}
impl Neg for Jet {
    type Output = Self;
    fn neg(self) -> Self {
        Self {
            v: -self.v,
            d: -self.d,
            dd: -self.dd,
        }
    }
}
impl Mul for Jet {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        Self {
            v: self.v * o.v,
            d: self.d * o.v + self.v * o.d,
            dd: self.dd * o.v + 2.0 * self.d * o.d + self.v * o.dd,
        }
    }
}
impl Mul<f64> for Jet {
    type Output = Self;
    fn mul(self, o: f64) -> Self {
        Self {
            v: self.v * o,
            d: self.d * o,
            dd: self.dd * o,
        }
    }
}
impl Div for Jet {
    type Output = Self;
    fn div(self, o: Self) -> Self {
        let q = self.v / o.v;
        let d = (self.d - q * o.d) / o.v;
        let dd = (self.dd - 2.0 * d * o.d - q * o.dd) / o.v;
        Self { v: q, d, dd }
    }
}
