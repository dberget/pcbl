// SPDX-License-Identifier: Apache-2.0
//! Exact SI quantities. All intermediate arithmetic is checked, including
//! comparisons. A fractional grid coordinate is rejected at the PCB boundary.
use anyhow::{bail, ensure, Context, Result};
use std::cmp::Ordering;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ratio {
    pub num: i128,
    pub den: i128,
}
fn gcd(mut x: i128, mut y: i128) -> i128 {
    while y != 0 {
        (x, y) = (y, x % y)
    }
    x
}
fn mul(x: i128, y: i128) -> Result<i128> {
    x.checked_mul(y).context("quantity overflow")
}
impl Ratio {
    pub fn int(x: i128) -> Self {
        Self { num: x, den: 1 }
    }
    fn new(n: i128, d: i128) -> Result<Self> {
        ensure!(d != 0, "division by zero");
        ensure!(n != i128::MIN && d != i128::MIN, "quantity overflow");
        let k = gcd(n.abs(), d.abs()) * d.signum();
        Ok(Self {
            num: n / k,
            den: d / k,
        })
    }
    pub fn decimal(s: &str) -> Result<Self> {
        let (a, b) = s.split_once('.').unwrap_or((s, ""));
        ensure!(b.len() <= 24, "more than 24 decimal places");
        Self::new(
            format!("{a}{b}")
                .parse::<i128>()
                .context("invalid numeric literal")?,
            10i128.pow(b.len() as u32),
        )
    }
    fn times(self, b: Self) -> Result<Self> {
        let g = gcd(self.num.abs(), b.den);
        let h = gcd(b.num.abs(), self.den);
        Self::new(mul(self.num / g, b.num / h)?, mul(self.den / h, b.den / g)?)
    }
    pub fn scale(self, n: i128) -> Result<Self> {
        self.times(Self::int(n))
    }
    pub fn integer(self) -> Result<i128> {
        ensure!(
            self.den == 1,
            "fractional value off grid: {}/{}",
            self.num,
            self.den
        );
        Ok(self.num)
    }
    fn pair(self, b: Self) -> Result<(i128, i128)> {
        let g = gcd(self.den, b.den);
        Ok((mul(self.num, b.den / g)?, mul(b.num, self.den / g)?))
    }
    pub fn apply(self, op: &str, b: Self) -> Result<Self> {
        match op {
            "+" | "-" => {
                let (a, c) = self.pair(b)?;
                let n = if op == "+" {
                    a.checked_add(c)
                } else {
                    a.checked_sub(c)
                }
                .context("quantity overflow")?;
                Self::new(n, mul(self.den / gcd(self.den, b.den), b.den)?)
            }
            "*" => self.times(b),
            "/" => self.times(Self::new(b.den, b.num)?),
            "%" => {
                ensure!(b.num != 0, "division by zero");
                Ok(Self::int(self.num % b.num))
            }
            "&&" => Ok(Self::int((self.num != 0 && b.num != 0) as i128)),
            "||" => Ok(Self::int((self.num != 0 || b.num != 0) as i128)),
            _ => {
                let (a, c) = self.pair(b)?;
                let o = a.cmp(&c);
                Ok(Self::int(match op {
                    "==" => o == Ordering::Equal,
                    "!=" => o != Ordering::Equal,
                    "<" => a < c,
                    "<=" => a <= c,
                    ">" => a > c,
                    ">=" => a >= c,
                    _ => bail!("unknown operator {op}"),
                } as i128))
            }
        }
    }
    pub fn display(self) -> String {
        let mut n = self.num.abs();
        let mut s = if self.num < 0 {
            "-".to_owned()
        } else {
            String::new()
        };
        s.push_str(&(n / self.den).to_string());
        n %= self.den;
        if n != 0 {
            s.push('.')
        }
        for _ in 0..36 {
            if n == 0 {
                return s;
            }
            let Some(v) = n.checked_mul(10) else { break };
            s.push_str(&(v / self.den).to_string());
            n = v % self.den
        }
        if n == 0 {
            s
        } else {
            format!("{}/{}", self.num, self.den)
        }
    }
}

// Unit, quantity name and exact SI conversion, largest useful prefix first.
const UNITS: &[(&str, &str, i128, i128)] = &[
    ("mm", "Length", 1, 1000),
    ("um", "Length", 1, 1000000),
    ("nm", "Length", 1, 1000000000),
    ("mil", "Length", 254, 10000000),
    ("kV", "Voltage", 1000, 1),
    ("V", "Voltage", 1, 1),
    ("mV", "Voltage", 1, 1000),
    ("uV", "Voltage", 1, 1000000),
    ("A", "Current", 1, 1),
    ("mA", "Current", 1, 1000),
    ("uA", "Current", 1, 1000000),
    ("nA", "Current", 1, 1000000000),
    ("S", "Conductance", 1, 1),
    ("MOhm", "Resistance", 1000000, 1),
    ("kOhm", "Resistance", 1000, 1),
    ("Ohm", "Resistance", 1, 1),
    ("mOhm", "Resistance", 1, 1000),
    ("W", "Power", 1, 1),
    ("mW", "Power", 1, 1000),
    ("uW", "Power", 1, 1000000),
    ("F", "Capacitance", 1, 1),
    ("mF", "Capacitance", 1, 1000),
    ("uF", "Capacitance", 1, 1000000),
    ("nF", "Capacitance", 1, 1000000000),
    ("pF", "Capacitance", 1, 1000000000000),
    ("H", "Inductance", 1, 1),
    ("mH", "Inductance", 1, 1000),
    ("uH", "Inductance", 1, 1000000),
    ("nH", "Inductance", 1, 1000000000),
    ("s", "Time", 1, 1),
    ("ms", "Time", 1, 1000),
    ("us", "Time", 1, 1000000),
    ("ns", "Time", 1, 1000000000),
    ("GHz", "Frequency", 1000000000, 1),
    ("MHz", "Frequency", 1000000, 1),
    ("kHz", "Frequency", 1000, 1),
    ("Hz", "Frequency", 1, 1),
    ("C", "Charge", 1, 1),
    ("mC", "Charge", 1, 1000),
    ("uC", "Charge", 1, 1000000),
    ("J", "Energy", 1, 1),
    ("mJ", "Energy", 1, 1000),
    ("uJ", "Energy", 1, 1000000),
];
pub fn unit(s: &str) -> Option<(&'static str, Ratio)> {
    UNITS
        .iter()
        .find(|u| u.0 == s)
        .map(|u| (u.1, Ratio { num: u.2, den: u.3 }))
}
pub fn known(s: &str) -> bool {
    matches!(s, "Int" | "Scalar" | "Bool") || UNITS.iter().any(|u| u.1 == s)
}
pub fn label(ty: &str, v: Ratio) -> Result<String> {
    let mut fallback = None;
    for &(u, t, n, d) in UNITS {
        if t != ty {
            continue;
        }
        let q = v.times(Ratio { num: d, den: n })?;
        fallback = Some(format!("{} {u}", q.display()));
        if q.num.abs() >= q.den || q.num == 0 {
            break;
        }
    }
    fallback.context("expected electrical quantity")
}

// The dimensions with named products also admit both inverse quotients.
const PRODUCTS: &[(&str, &str, &str)] = &[
    ("Voltage", "Current", "Power"),
    ("Current", "Resistance", "Voltage"),
    ("Capacitance", "Resistance", "Time"),
    ("Time", "Frequency", "Scalar"),
    ("Resistance", "Conductance", "Scalar"),
    ("Current", "Time", "Charge"),
    ("Capacitance", "Voltage", "Charge"),
    ("Power", "Time", "Energy"),
    ("Charge", "Voltage", "Energy"),
    ("Resistance", "Time", "Inductance"),
    ("Inductance", "Frequency", "Resistance"),
    ("Power", "Resistance", "VoltageSquared"),
    ("Voltage", "Voltage", "VoltageSquared"),
    ("Current", "Current", "CurrentSquared"),
    ("CurrentSquared", "Resistance", "Power"),
];
pub fn result(a: &str, op: &str, b: &str) -> Result<String> {
    let number = |t: &str| matches!(t, "Scalar" | "Int");
    let same = a == b || number(a) && number(b);
    let numeric = if a == b { a } else { "Scalar" };
    let t = match op {
        "==" | "!=" if same => "Bool",
        "&&" | "||" if a == "Bool" && b == "Bool" => "Bool",
        "<" | ">" | "<=" | ">=" if same && a != "Bool" => "Bool",
        "+" | "-" if same && a != "Bool" => numeric,
        "%" if a == "Int" && b == "Int" => "Int",
        "*" if number(a) && b != "Bool" => {
            if number(b) {
                numeric
            } else {
                b
            }
        }
        "*" | "/" if number(b) && a != "Bool" => {
            if number(a) {
                if op == "/" {
                    "Scalar"
                } else {
                    numeric
                }
            } else {
                a
            }
        }
        "/" if same && a != "Bool" => "Scalar",
        "*" | "/" if a != "Bool" && b != "Bool" => {
            for &(x, y, z) in PRODUCTS {
                if op == "*" && ((a, b) == (x, y) || (a, b) == (y, x)) {
                    return Ok(z.into());
                }
                if op == "/" && (a == z || (number(a) && z == "Scalar")) {
                    if b == x {
                        return Ok(y.into());
                    }
                    if b == y {
                        return Ok(x.into());
                    }
                }
            }
            bail!("invalid dimensions: {a} {op} {b}")
        }
        _ => bail!("type mismatch: {a} {op} {b}"),
    };
    Ok(t.into())
}

#[derive(Clone, Debug)]
pub struct Constant {
    pub ty: String,
    pub value: Ratio,
}
