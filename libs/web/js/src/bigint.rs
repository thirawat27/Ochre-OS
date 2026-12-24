//! Arbitrary-precision integers (BigInt): sign and magnitude, schoolbook
//! arithmetic, limited in size so no operation runs for long.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

/// Most 32-bit digits in a value (about 32,000 decimal digits).
const MAX_DIGITS: usize = 3400;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct BigInt {
    neg: bool,
    /// Little-endian, without leading zeros.
    mag: Vec<u32>,
}

/// A result too large to hold.
#[derive(Debug, PartialEq, Eq)]
pub struct TooBig;
pub type Big = Result<BigInt, TooBig>;

fn cmp_mag(a: &[u32], b: &[u32]) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.iter().rev().cmp(b.iter().rev()))
}
fn add_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(a.len().max(b.len()) + 1);
    let mut c = 0u64;
    for i in 0..a.len().max(b.len()) {
        c += *a.get(i).unwrap_or(&0) as u64 + *b.get(i).unwrap_or(&0) as u64;
        out.push(c as u32);
        c >>= 32;
    }
    out.push(c as u32);
    out
}
/// `a - b` for `a >= b`.
fn sub_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(a.len());
    let mut c = 0i64;
    for (i, x) in a.iter().enumerate() {
        c += *x as i64 - *b.get(i).unwrap_or(&0) as i64;
        out.push(c as u32);
        c >>= 32;
    }
    out
}

impl BigInt {
    fn new(neg: bool, mut mag: Vec<u32>) -> Big {
        while mag.last() == Some(&0) {
            mag.pop();
        }
        if mag.len() > MAX_DIGITS {
            return Err(TooBig);
        }
        Ok(BigInt { neg: neg && !mag.is_empty(), mag })
    }
    pub fn from_i64(v: i64) -> BigInt {
        let m = v.unsigned_abs();
        BigInt::new(v < 0, vec![m as u32, (m >> 32) as u32]).unwrap_or_default()
    }
    pub fn from_u64(m: u64) -> BigInt {
        BigInt::new(false, vec![m as u32, (m >> 32) as u32]).unwrap_or_default()
    }
    /// From an integral number.
    pub fn from_f64(v: f64) -> Option<BigInt> {
        if !crate::value::is_int(v) {
            return None;
        }
        let bits = v.abs().to_bits();
        let e = (bits >> 52) as i32 - 1075;
        let m = bits & ((1 << 52) - 1) | 1 << 52;
        let b = if v == 0.0 {
            BigInt::default()
        } else if e >= 0 {
            BigInt::from_u64(m).shl(e as i64).ok()?
        } else {
            BigInt::from_u64(m >> -e)
        };
        BigInt::new(v < 0.0, b.mag).ok()
    }
    pub fn is_zero(&self) -> bool {
        self.mag.is_empty()
    }
    pub fn is_neg(&self) -> bool {
        self.neg
    }
    pub fn hash(&self) -> u32 {
        self.mag.iter().fold(self.neg as u32, |h, d| (h.rotate_left(5) ^ d).wrapping_mul(0x9e37_79b9))
    }
    fn bits(&self) -> usize {
        self.mag.len() * 32 - self.mag.last().map_or(0, |d| d.leading_zeros() as usize)
    }
    /// The nearest number, ties to even.
    pub fn to_f64(&self) -> f64 {
        let n = self.bits();
        if n > 1024 {
            return if self.neg { f64::NEG_INFINITY } else { f64::INFINITY };
        }
        let v = if n <= 64 {
            self.low_u64_mag() as f64
        } else {
            // The top 64 bits, the last one set if anything below is.
            let s = n - 64;
            let top = BigInt { neg: false, mag: self.mag.clone() }.shr(s as i64).unwrap_or_default().low_u64_mag();
            let rest = (0..s).any(|i| self.mag[i / 32] >> (i % 32) & 1 != 0);
            cmath::scalbn((top | rest as u64) as f64, s as i32)
        };
        if self.neg { -v } else { v }
    }
    fn low_u64_mag(&self) -> u64 {
        *self.mag.first().unwrap_or(&0) as u64 | (*self.mag.get(1).unwrap_or(&0) as u64) << 32
    }
    /// The value modulo 2^64.
    pub fn to_u64(&self) -> u64 {
        let m = self.low_u64_mag();
        if self.neg { m.wrapping_neg() } else { m }
    }
    pub fn parse(s: &str, radix: u32) -> Option<BigInt> {
        if s.is_empty() || s.len() > MAX_DIGITS * 32 {
            return None;
        }
        let mut mag: Vec<u32> = Vec::new();
        for c in s.chars() {
            let mut c = c.to_digit(radix)? as u64;
            for d in &mut mag {
                c += *d as u64 * radix as u64;
                *d = c as u32;
                c >>= 32;
            }
            if c > 0 {
                mag.push(c as u32);
            }
            if mag.len() > MAX_DIGITS {
                return None;
            }
        }
        BigInt::new(false, mag).ok()
    }
    /// StringToBigInt: white space around, an optional sign or radix prefix.
    pub fn from_text(s: &str) -> Option<BigInt> {
        let t = s.trim();
        if t.is_empty() {
            return Some(BigInt::default());
        }
        for (p, r) in [("0x", 16), ("0X", 16), ("0o", 8), ("0O", 8), ("0b", 2), ("0B", 2)] {
            if let Some(d) = t.strip_prefix(p) {
                return BigInt::parse(d, r);
            }
        }
        match t.strip_prefix('-') {
            Some(d) => BigInt::parse(d, 10).map(|b| b.negate()),
            None => BigInt::parse(t.strip_prefix('+').unwrap_or(t), 10),
        }
    }
    pub fn to_text(&self, radix: u32) -> String {
        if self.is_zero() {
            return String::from("0");
        }
        // Peel off as many digits at a time as fit in 32 bits.
        let mut chunk = radix;
        let mut n = 1;
        while let Some(c) = chunk.checked_mul(radix) {
            chunk = c;
            n += 1;
        }
        let mut mag = self.mag.clone();
        let mut out: Vec<char> = Vec::new();
        while !mag.is_empty() {
            let mut r = 0u64;
            for d in mag.iter_mut().rev() {
                let v = r << 32 | *d as u64;
                *d = (v / chunk as u64) as u32;
                r = v % chunk as u64;
            }
            while mag.last() == Some(&0) {
                mag.pop();
            }
            for _ in 0..n {
                if mag.is_empty() && r == 0 {
                    break;
                }
                out.push(char::from_digit((r % radix as u64) as u32, radix).unwrap_or('0'));
                r /= radix as u64;
            }
        }
        if self.neg {
            out.push('-');
        }
        out.iter().rev().collect()
    }
    pub fn negate(&self) -> BigInt {
        BigInt { neg: !self.neg && !self.is_zero(), mag: self.mag.clone() }
    }
    pub fn add(&self, o: &BigInt) -> Big {
        if self.neg == o.neg {
            return BigInt::new(self.neg, add_mag(&self.mag, &o.mag));
        }
        match cmp_mag(&self.mag, &o.mag) {
            Ordering::Less => BigInt::new(o.neg, sub_mag(&o.mag, &self.mag)),
            _ => BigInt::new(self.neg, sub_mag(&self.mag, &o.mag)),
        }
    }
    pub fn sub(&self, o: &BigInt) -> Big {
        self.add(&o.negate())
    }
    pub fn mul(&self, o: &BigInt) -> Big {
        if self.mag.len() + o.mag.len() > MAX_DIGITS + 1 {
            return Err(TooBig);
        }
        let mut out = vec![0u32; self.mag.len() + o.mag.len()];
        for (i, a) in self.mag.iter().enumerate() {
            let mut c = 0u64;
            for (j, b) in o.mag.iter().enumerate() {
                c += *a as u64 * *b as u64 + out[i + j] as u64;
                out[i + j] = c as u32;
                c >>= 32;
            }
            out[i + o.mag.len()] = c as u32;
        }
        BigInt::new(self.neg != o.neg, out)
    }
    /// Quotient toward zero and remainder; `None` when dividing by zero.
    pub fn div_rem(&self, o: &BigInt) -> Option<(BigInt, BigInt)> {
        if o.is_zero() {
            return None;
        }
        let mut q = vec![0u32; self.mag.len()];
        let mut r: Vec<u32> = Vec::new();
        if let [d] = o.mag[..] {
            let mut c = 0u64;
            for i in (0..self.mag.len()).rev() {
                let v = c << 32 | self.mag[i] as u64;
                q[i] = (v / d as u64) as u32;
                c = v % d as u64;
            }
            r.push(c as u32);
        } else if cmp_mag(&self.mag, &o.mag) == Ordering::Less {
            r = self.mag.clone();
        } else {
            // Knuth's algorithm D on normalised digits.
            let s = o.mag[o.mag.len() - 1].leading_zeros() as i64;
            let b = BigInt { neg: false, mag: o.mag.clone() }.shl(s).ok()?.mag;
            let mut a = BigInt { neg: false, mag: self.mag.clone() }.shl(s).unwrap_or_default().mag;
            a.resize(self.mag.len() + 1, 0);
            let n = b.len();
            for j in (0..=a.len() - n - 1).rev() {
                let top = (a[j + n] as u64) << 32 | a[j + n - 1] as u64;
                let mut qh = top / b[n - 1] as u64;
                let mut rh = top % b[n - 1] as u64;
                while qh > u32::MAX as u64 || qh * b[n - 2] as u64 > (rh << 32 | a[j + n - 2] as u64) {
                    qh -= 1;
                    rh += b[n - 1] as u64;
                    if rh > u32::MAX as u64 {
                        break;
                    }
                }
                let (mut borrow, mut carry) = (0i64, 0u64);
                for i in 0..n {
                    carry += qh * b[i] as u64;
                    borrow += a[i + j] as i64 - (carry as u32) as i64;
                    a[i + j] = borrow as u32;
                    borrow >>= 32;
                    carry >>= 32;
                }
                borrow += a[j + n] as i64 - carry as i64;
                a[j + n] = borrow as u32;
                if borrow < 0 {
                    qh -= 1;
                    let mut c = 0u64;
                    for i in 0..n {
                        c += a[i + j] as u64 + b[i] as u64;
                        a[i + j] = c as u32;
                        c >>= 32;
                    }
                    a[j + n] = a[j + n].wrapping_add(c as u32);
                }
                if j < q.len() {
                    q[j] = qh as u32;
                }
            }
            a.truncate(n);
            r = BigInt::new(false, a).ok()?.shr(s).ok()?.mag;
        }
        Some((BigInt::new(self.neg != o.neg, q).ok()?, BigInt::new(self.neg, r).ok()?))
    }
    pub fn pow(&self, mut e: u64) -> Big {
        let mut b = self.clone();
        let mut r = BigInt::from_i64(1);
        if self.mag.is_empty() || self.mag == [1] {
            return Ok(if e == 0 || !self.is_zero() && (!self.neg || e.is_multiple_of(2)) { r } else { b });
        }
        while e > 0 {
            if e & 1 == 1 {
                r = r.mul(&b)?;
            }
            e >>= 1;
            if e > 0 {
                b = b.mul(&b)?;
            }
        }
        Ok(r)
    }
    pub fn shl(&self, n: i64) -> Big {
        if n < 0 {
            return self.shr(n.checked_neg().ok_or(TooBig)?);
        }
        if self.is_zero() {
            return Ok(BigInt::default());
        }
        if n as u64 / 32 > MAX_DIGITS as u64 {
            return Err(TooBig);
        }
        let mut out = vec![0u32; n as usize / 32];
        let s = n % 32;
        let mut c = 0u64;
        for d in &self.mag {
            c |= (*d as u64) << s;
            out.push(c as u32);
            c >>= 32;
        }
        out.push(c as u32);
        BigInt::new(self.neg, out)
    }
    /// Shift right, rounding down.
    pub fn shr(&self, n: i64) -> Big {
        if n < 0 {
            return self.shl(n.checked_neg().ok_or(TooBig)?);
        }
        let w = (n / 32) as usize;
        if w >= self.mag.len() {
            return Ok(if self.neg { BigInt::from_i64(-1) } else { BigInt::default() });
        }
        let s = n % 32;
        let out = (w..self.mag.len()).map(|i| ((self.mag[i] as u64 | (*self.mag.get(i + 1).unwrap_or(&0) as u64) << 32) >> s) as u32).collect();
        let lost = self.mag[..w].iter().any(|&d| d != 0) || self.mag[w] & ((1u64 << s) - 1) as u32 != 0;
        let r = BigInt::new(self.neg, out)?;
        if self.neg && lost { r.sub(&BigInt::from_i64(1)) } else { Ok(r) }
    }
    /// Two's complement digits, `n` of them.
    fn twos(&self, n: usize) -> Vec<u32> {
        let mut v = self.mag.clone();
        v.resize(n.max(v.len()), 0);
        if self.neg {
            let mut c = 1u64;
            for d in &mut v {
                c += !*d as u64;
                *d = c as u32;
                c >>= 32;
            }
        }
        v
    }
    fn from_twos(mut v: Vec<u32>, neg: bool) -> Big {
        if neg {
            let mut c = 1u64;
            for d in &mut v {
                c += !*d as u64;
                *d = c as u32;
                c >>= 32;
            }
        }
        BigInt::new(neg, v)
    }
    pub fn bitop(&self, o: &BigInt, f: fn(u32, u32) -> u32) -> Big {
        let n = self.mag.len().max(o.mag.len()) + 1;
        let v: Vec<u32> = self.twos(n).iter().zip(o.twos(n)).map(|(a, b)| f(*a, b)).collect();
        let neg = v[n - 1] >> 31 == 1;
        BigInt::from_twos(v, neg)
    }
    /// The value modulo 2^bits, signed or not (`asIntN`, `asUintN`).
    pub fn wrap(&self, bits: usize, signed: bool) -> Big {
        if bits == 0 {
            return Ok(BigInt::default());
        }
        let n = bits.div_ceil(32);
        if n > MAX_DIGITS {
            return if self.neg && !signed { Err(TooBig) } else { Ok(self.clone()) };
        }
        let mut v = self.twos(n);
        v.truncate(n);
        let top = (bits - 1) % 32;
        let neg = signed && v[n - 1] >> top & 1 == 1;
        let keep = if top == 31 { u32::MAX } else { (1 << (top + 1)) - 1 };
        v[n - 1] = if neg { v[n - 1] | !keep } else { v[n - 1] & keep };
        BigInt::from_twos(v, neg)
    }
}

impl Ord for BigInt {
    fn cmp(&self, o: &BigInt) -> Ordering {
        match (self.neg, o.neg) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => cmp_mag(&self.mag, &o.mag),
            (true, true) => cmp_mag(&o.mag, &self.mag),
        }
    }
}
impl PartialOrd for BigInt {
    fn partial_cmp(&self, o: &BigInt) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(s: &str) -> BigInt {
        BigInt::from_text(s).unwrap()
    }

    #[test]
    fn division_undoes_multiplication() {
        // Pseudo-random operands of many sizes, digits near the carry limits included.
        let mut x = 0x1234_5678_9abc_def1u64;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            if x.is_multiple_of(5) { u32::MAX } else { x as u32 }
        };
        for i in 0..3000usize {
            let a = BigInt::new(i % 3 == 0, (0..1 + i % 9).map(|_| next()).collect()).unwrap();
            let d = BigInt::new(i % 2 == 0, (0..1 + i % 5).map(|_| next() | 1).collect()).unwrap();
            let (q, r) = a.div_rem(&d).unwrap();
            assert_eq!(q.mul(&d).unwrap().add(&r).unwrap(), a);
            assert!(cmp_mag(&r.mag, &d.mag) == Ordering::Less);
            assert_eq!(b(&a.to_text(10)), a);
        }
    }

    #[test]
    fn values_from_the_specification() {
        assert_eq!(b("-7").div_rem(&b("2")).unwrap(), (b("-3"), b("-1")));
        assert_eq!(b("2").pow(100).unwrap().to_text(10), "1267650600228229401496703205376");
        assert_eq!(b("-5").shr(1).unwrap(), b("-3"));
        assert_eq!(b("-5").bitop(&b("3"), |a, b| a & b).unwrap(), b("3"));
        assert_eq!(b("-1").wrap(64, false).unwrap().to_text(16), "ffffffffffffffff");
        assert_eq!(b("255").wrap(8, true).unwrap(), b("-1"));
        assert_eq!(b("9007199254740993").to_f64(), 9007199254740992.0);
        assert_eq!(BigInt::from_f64(1e21).unwrap().to_text(10), "1000000000000000000000");
        assert_eq!(b("0x1F"), b("31"));
        assert!(BigInt::from_text("1.5").is_none() && BigInt::from_text("- 1").is_none());
        assert_eq!(b("2").pow(1 << 40), Err(TooBig));
    }
}
