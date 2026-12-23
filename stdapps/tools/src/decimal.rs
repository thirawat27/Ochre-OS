//! Decimal numbers of any length, for `bc`. Nothing is rounded: digits that are too many are cut off.

use std::cmp::Ordering;

/// Digits of one number, so that `9^9^9` ends with a message and not with a full memory.
pub const MOST: usize = 20_000;
const BASE: u64 = 1_000_000_000;

/// A whole number without a sign: groups of nine digits, the lowest first, and no zeros on top.
type Big = Vec<u32>;

fn trim(mut a: Big) -> Big {
    while a.last() == Some(&0) {
        a.pop();
    }
    a
}

fn digits(a: &[u32]) -> usize {
    a.last().map_or(0, |t| (a.len() - 1) * 9 + t.ilog10() as usize + 1)
}

fn compare(a: &[u32], b: &[u32]) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.iter().rev().cmp(b.iter().rev()))
}

fn add(a: &[u32], b: &[u32]) -> Big {
    let mut over = 0;
    let mut sum = Vec::with_capacity(a.len().max(b.len()) + 1);
    for i in 0..a.len().max(b.len()) {
        let v = a.get(i).unwrap_or(&0) + b.get(i).unwrap_or(&0) + over;
        sum.push(v % BASE as u32);
        over = v / BASE as u32;
    }
    sum.push(over);
    trim(sum)
}

/// `a - b`; `b` is not the larger one.
fn sub(a: &[u32], b: &[u32]) -> Big {
    let mut over = 0;
    let left = a.iter().enumerate().map(|(i, x)| {
        let v = i64::from(*x) - i64::from(*b.get(i).unwrap_or(&0)) - over;
        over = i64::from(v < 0);
        (v + over * BASE as i64) as u32
    });
    trim(left.collect())
}

fn mul(a: &[u32], b: &[u32]) -> Big {
    let mut all = vec![0u32; a.len() + b.len()];
    for (i, x) in a.iter().enumerate() {
        let mut over = 0;
        for (j, y) in b.iter().enumerate() {
            let v = u64::from(*x) * u64::from(*y) + u64::from(all[i + j]) + over;
            all[i + j] = (v % BASE) as u32;
            over = v / BASE;
        }
        all[i + b.len()] = over as u32;
    }
    trim(all)
}

fn by_small(a: &[u32], b: u32) -> (Big, u32) {
    let mut rest = 0;
    let mut q = vec![0; a.len()];
    for (i, x) in a.iter().enumerate().rev() {
        let v = rest * BASE + u64::from(*x);
        q[i] = (v / u64::from(b)) as u32;
        rest = v % u64::from(b);
    }
    (trim(q), rest as u32)
}

/// `a / b` and what is left, by hand as in school (Knuth's algorithm D). `b` is not zero.
fn div(a: &[u32], b: &[u32]) -> (Big, Big) {
    if compare(a, b).is_lt() {
        return (Vec::new(), a.to_vec());
    }
    if b.len() == 1 {
        let (q, r) = by_small(a, b[0]);
        return (q, trim(vec![r]));
    }
    // With a large first group the guess is at most two too high.
    let factor = (BASE / (u64::from(b[b.len() - 1]) + 1)) as u32;
    let (mut a, b) = (mul(a, &[factor]), mul(b, &[factor]));
    let n = b.len();
    a.push(0);
    let mut q = vec![0; a.len() - n];
    let (top, second) = (u64::from(b[n - 1]), u64::from(b[n - 2]));
    for j in (0..a.len() - n).rev() {
        let high = u64::from(a[j + n]) * BASE + u64::from(a[j + n - 1]);
        let (mut guess, mut rest) = (high / top, high % top);
        while guess >= BASE || guess * second > rest * BASE + u64::from(a[j + n - 2]) {
            guess -= 1;
            rest += top;
            if rest >= BASE {
                break;
            }
        }
        let mut over = 0i64;
        for i in 0..n {
            let v = i64::from(a[i + j]) - over - (guess * u64::from(b[i])) as i64;
            over = -v.div_euclid(BASE as i64);
            a[i + j] = v.rem_euclid(BASE as i64) as u32;
        }
        let v = i64::from(a[j + n]) - over;
        a[j + n] = v.rem_euclid(BASE as i64) as u32;
        if v < 0 {
            // One too high: a `b` comes back.
            guess -= 1;
            let mut over = 0;
            for i in 0..n {
                let v = a[i + j] + b[i] + over;
                a[i + j] = v % BASE as u32;
                over = v / BASE as u32;
            }
            a[j + n] = (a[j + n] + over) % BASE as u32;
        }
        q[j] = guess as u32;
    }
    (trim(q), by_small(&trim(a), factor).0)
}

/// `a` times ten to the power of `n`.
fn shift(a: &[u32], n: usize) -> Big {
    if a.is_empty() {
        return Vec::new();
    }
    let mut all = vec![0; n / 9];
    all.extend(mul(a, &[10u32.pow(n as u32 % 9)]));
    all
}

/// `a` divided by ten to the power of `n`, without what comes after the point.
fn unshift(a: &[u32], n: usize) -> Big {
    if a.len() <= n / 9 { Vec::new() } else { by_small(&a[n / 9..], 10u32.pow(n as u32 % 9)).0 }
}

/// The whole part of the square root.
fn root(a: &[u32]) -> Big {
    if a.is_empty() {
        return Vec::new();
    }
    // From above it gets closer with every step.
    let mut x = shift(&[1], digits(a).div_ceil(2));
    loop {
        let next = by_small(&add(&x, &div(a, &x).0), 2).0;
        if compare(&next, &x).is_ge() {
            return x;
        }
        x = next;
    }
}

/// A decimal number: `all` with `scale` digits after the point.
#[derive(Debug, Clone, Default)]
pub struct Num {
    pub minus: bool,
    all: Big,
    pub scale: usize,
}

pub type Told<T> = Result<T, String>;

fn too_long<T>() -> Told<T> {
    Err(format!("this number has more than {MOST} digits"))
}

impl Num {
    fn new(minus: bool, all: Big, scale: usize) -> Told<Self> {
        if digits(&all).max(scale) > MOST {
            return too_long();
        }
        Ok(Self { minus: minus && !all.is_empty(), all, scale })
    }

    pub fn of(n: usize) -> Self {
        let n = n as u64;
        Self { minus: false, all: trim(vec![(n % BASE) as u32, (n / BASE % BASE) as u32, (n / BASE / BASE) as u32]), scale: 0 }
    }

    /// Reads digits (0-9 and A-F) of a base from 2 to 16.
    pub fn read(s: &str, base: u32) -> Told<Self> {
        let (whole, part) = s.split_once('.').unwrap_or((s, ""));
        let text = format!("{whole}{part}");
        if part.contains('.') || text.is_empty() {
            return Err(format!("'{s}' is no number"));
        }
        // One digit alone means the same in every base: so `ibase=A` always leads back to ten.
        let limit = if text.len() == 1 { 16 } else { base };
        let values: Vec<u32> =
            text.chars().map(|c| c.to_digit(16).filter(|d| *d < limit)).collect::<Option<_>>().ok_or_else(|| format!("'{s}' is no number of base {base}"))?;
        if values.len() > MOST {
            return too_long();
        }
        if base == 10 && limit == 10 {
            let groups = values.rchunks(9).map(|g| g.iter().fold(0, |v, d| v * 10 + d));
            return Self::new(false, trim(groups.collect()), part.len());
        }
        let mut all = Big::new();
        for d in values {
            all = add(&mul(&all, &[base]), &trim(vec![d]));
        }
        let below = (0..part.len()).fold(vec![1], |p, _| mul(&p, &[base]));
        Self { all, ..Self::default() }.over(&Self { all: below, ..Self::default() }, part.len())
    }

    pub fn is_zero(&self) -> bool {
        self.all.is_empty()
    }

    /// How many digits it has.
    pub fn length(&self) -> usize {
        digits(&self.all).max(self.scale).max(1)
    }

    /// With so many digits after the point.
    pub fn with(&self, scale: usize) -> Told<Self> {
        let all = if scale >= self.scale { shift(&self.all, scale - self.scale) } else { unshift(&self.all, self.scale - scale) };
        Self::new(self.minus, all, scale)
    }

    pub fn negative(mut self) -> Self {
        self.minus = !self.minus && !self.all.is_empty();
        self
    }

    /// Without its sign.
    fn size(self) -> Self {
        Self { minus: false, ..self }
    }

    pub fn plus(&self, o: &Self) -> Told<Self> {
        let scale = self.scale.max(o.scale);
        let (a, b) = (self.with(scale)?, o.with(scale)?);
        if a.minus == b.minus {
            return Self::new(a.minus, add(&a.all, &b.all), scale);
        }
        match compare(&a.all, &b.all) {
            Ordering::Less => Self::new(b.minus, sub(&b.all, &a.all), scale),
            _ => Self::new(a.minus, sub(&a.all, &b.all), scale),
        }
    }

    pub fn less(&self, o: &Self) -> Told<Self> {
        self.plus(&o.clone().negative())
    }

    pub fn order(&self, o: &Self) -> Told<Ordering> {
        let d = self.less(o)?;
        Ok(if d.all.is_empty() {
            Ordering::Equal
        } else if d.minus {
            Ordering::Less
        } else {
            Ordering::Greater
        })
    }

    pub fn times(&self, o: &Self, scale: usize) -> Told<Self> {
        let whole = self.scale + o.scale;
        if digits(&self.all) + digits(&o.all) > 4 * MOST {
            return too_long();
        }
        let to = whole.min(scale.max(self.scale).max(o.scale));
        Self::new(self.minus != o.minus, unshift(&mul(&self.all, &o.all), whole - to), to)
    }

    pub fn over(&self, o: &Self, scale: usize) -> Told<Self> {
        if o.all.is_empty() {
            return Err("nothing can be divided by zero".into());
        }
        let up = scale + o.scale;
        let q = if up >= self.scale { div(&shift(&self.all, up - self.scale), &o.all) } else { div(&self.all, &shift(&o.all, self.scale - up)) };
        Self::new(self.minus != o.minus, q.0, scale)
    }

    pub fn rest(&self, o: &Self, scale: usize) -> Told<Self> {
        let q = self.over(o, scale)?;
        let back = Self { minus: q.minus != o.minus, all: mul(&q.all, &o.all), scale: q.scale + o.scale };
        self.less(&back)?.with(self.scale.max(scale + o.scale))
    }

    pub fn power(&self, o: &Self, scale: usize) -> Told<Self> {
        let whole = o.with(0)?;
        if whole.order(o)?.is_ne() {
            return Err("a power has to be a whole number".into());
        }
        let mut n = match whole.small() {
            Some(n) => n,
            // 0 and 1 stay what they are; for -1 it counts whether the power is even.
            None if self.scale == 0 && matches!(self.all[..], [] | [1]) => whole.all[0] as usize % 2 + 2,
            None => return too_long(),
        };
        let to = self.scale.saturating_mul(n).min(scale.max(self.scale));
        let (mut all, mut x) = (Self::of(1), self.clone());
        while n > 0 {
            // Exact on the way: digits are cut off only at the end.
            if n % 2 == 1 {
                all = all.times(&x, usize::MAX)?;
            }
            n /= 2;
            if n > 0 {
                x = x.times(&x, usize::MAX)?;
            }
        }
        if whole.minus { Self::of(1).over(&all, scale) } else { all.with(to) }
    }

    pub fn square_root(&self, scale: usize) -> Told<Self> {
        if self.minus {
            return Err("a number below zero has no square root".into());
        }
        let scale = scale.max(self.scale);
        Self::new(false, root(&shift(&self.all, 2 * scale - self.scale)), scale)
    }

    /// The whole part as a number to count with, without its sign.
    pub fn small(&self) -> Option<usize> {
        match unshift(&self.all, self.scale)[..] {
            [] => Some(0),
            [a] => Some(a as usize),
            _ => None,
        }
    }

    // ---- The functions of `bc -l`. Each one works with more digits than it returns. ----

    /// Cuts off the digits that were only for working. What is as good as 1.000 does not become 0.999.
    fn settle(&self, scale: usize) -> Told<Self> {
        let bit = Self { minus: self.minus, all: vec![5], scale: scale + 6 };
        if self.is_zero() { self.with(scale) } else { self.plus(&bit)?.with(scale) }
    }

    /// The sum of `first` and what `next` makes of the part before, until nothing is left.
    fn sum(first: Self, mut next: impl FnMut(usize, &Self) -> Told<Self>) -> Told<Self> {
        let (mut sum, mut part) = (first.clone(), first);
        for i in 1.. {
            part = next(i, &part)?;
            if part.is_zero() {
                break;
            }
            sum = sum.plus(&part)?;
        }
        Ok(sum)
    }

    /// e to the power of it.
    pub fn exp(&self, scale: usize) -> Told<Self> {
        let whole = self.small().filter(|w| *w < 3 * MOST);
        let Some(whole) = whole else { return if self.minus { Self::default().with(scale) } else { too_long() } };
        // It is halved until it is small; the result is squared as often.
        let halves = (whole + 1).ilog2() as usize + 2;
        let w = scale + halves + whole * 4343 / 10_000 + 10;
        let x = self.over(&Self::of(1 << halves), w)?.size();
        let mut e = Self::sum(Self::of(1).with(w)?, |i, p| p.times(&x, w)?.over(&Self::of(i), w))?;
        for _ in 0..halves {
            e = e.times(&e, w)?;
        }
        if self.minus { Self::of(1).over(&e, scale + 10)? } else { e }.settle(scale)
    }

    /// The natural logarithm.
    pub fn ln(&self, scale: usize) -> Told<Self> {
        if self.minus || self.is_zero() {
            return Err("only numbers above zero have a logarithm".into());
        }
        let w = scale + self.scale + 20;
        let near = Self { minus: false, all: vec![1], scale: 1 };
        let one = Self::of(1);
        let (mut x, mut factor) = (self.with(w)?, 2);
        while x.less(&one)?.size().order(&near)?.is_gt() {
            x = x.square_root(w)?;
            factor *= 2;
        }
        let z = x.less(&one)?.over(&x.plus(&one)?, w)?;
        z.odd_powers(false, w)?.times(&Self::of(factor), w)?.settle(scale)
    }

    /// x ± x³/3 + x⁵/5 …
    fn odd_powers(&self, turns: bool, w: usize) -> Told<Self> {
        let square = self.times(self, w)?;
        let square = if turns { square.negative() } else { square };
        let mut power = self.clone();
        Self::sum(self.clone(), |i, _| {
            power = power.times(&square, w)?;
            power.over(&Self::of(2 * i + 1), w)
        })
    }

    /// The angle that has this tangent.
    pub fn atan(&self, scale: usize) -> Told<Self> {
        self.angle(scale + 20)?.settle(scale)
    }

    fn angle(&self, w: usize) -> Told<Self> {
        let near = Self { minus: false, all: vec![1], scale: 1 };
        let one = Self::of(1);
        let (mut x, mut factor) = (self.with(w.max(self.scale))?, 1);
        while x.clone().size().order(&near)?.is_gt() {
            // Half of the angle.
            x = x.over(&x.times(&x, w)?.plus(&one)?.square_root(w)?.plus(&one)?, w)?;
            factor *= 2;
        }
        x.odd_powers(true, w)?.times(&Self::of(factor), w)
    }

    pub fn sin(&self, scale: usize) -> Told<Self> {
        self.wave(false, scale)
    }

    pub fn cos(&self, scale: usize) -> Told<Self> {
        self.wave(true, scale)
    }

    fn wave(&self, quarter: bool, scale: usize) -> Told<Self> {
        let w = scale + digits(&self.all).saturating_sub(self.scale) + 20;
        // An eighth of the circle is the angle of 1.
        let eighth = Self::of(1).angle(w)?;
        let circle = eighth.times(&Self::of(8), w)?;
        let x = if quarter { self.plus(&eighth.times(&Self::of(2), w)?)? } else { self.clone() };
        let x = x.less(&x.over(&circle, 0)?.times(&circle, w)?)?.with(w)?;
        let square = x.times(&x, w)?.negative();
        Self::sum(x, |i, p| p.times(&square, w)?.over(&Self::of(2 * i * (2 * i + 1)), w))?.settle(scale)
    }

    /// Writes it in a base from 2 to 16.
    pub fn show(&self, base: u32) -> String {
        if self.all.is_empty() {
            return "0".into();
        }
        let sign = if self.minus { "-" } else { "" };
        if base == 10 {
            let text: String = self.all.iter().rev().map(|g| format!("{g:09}")).collect();
            let text = format!("{:0>1$}", text.trim_start_matches('0'), self.scale);
            let (whole, part) = text.split_at(text.len() - self.scale);
            return format!("{sign}{whole}{}{part}", if part.is_empty() { "" } else { "." });
        }
        let digit = |d: u32| char::from_digit(d, 16).unwrap_or('?').to_ascii_uppercase();
        let mut whole = unshift(&self.all, self.scale);
        let mut part = sub(&self.all, &shift(&whole, self.scale));
        let mut text = Vec::new();
        while !whole.is_empty() {
            let (q, r) = by_small(&whole, base);
            text.push(digit(r));
            whole = q;
        }
        let mut text: String = text.into_iter().rev().collect();
        if self.scale > 0 {
            text.push('.');
            // As many digits as say the same as the decimal ones.
            let (one, mut fine) = (shift(&[1], self.scale), vec![1]);
            while compare(&fine, &one).is_lt() {
                part = mul(&part, &[base]);
                let d = unshift(&part, self.scale);
                part = sub(&part, &shift(&d, self.scale));
                text.push(digit(d.first().copied().unwrap_or(0)));
                fine = mul(&fine, &[base]);
            }
        }
        format!("{sign}{text}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn division_goes_back() {
        let mut x = 7u64;
        let mut some = |n: usize| -> Big {
            let one = |x: &mut u64| {
                *x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
                // Groups at the edges are where guesses go wrong.
                match *x >> 61 {
                    0 => 0,
                    1 => BASE as u32 - 1,
                    _ => ((*x >> 20) % BASE) as u32,
                }
            };
            trim((0..n).map(|_| one(&mut x)).collect())
        };
        for i in 0..20_000 {
            let (a, b) = (some(i % 9), some(i % 5 + 1));
            if b.is_empty() {
                continue;
            }
            let (q, r) = div(&a, &b);
            assert!(compare(&r, &b).is_lt());
            assert_eq!(add(&mul(&q, &b), &r), a);
            let s = root(&a);
            assert!(compare(&mul(&s, &s), &a).is_le());
            let s = add(&s, &[1]);
            assert!(compare(&mul(&s, &s), &a).is_gt());
        }
    }

    #[test]
    fn numbers_have_bases() {
        let n = |s: &str, b| Num::read(s, b).unwrap();
        assert_eq!([n("FF", 16).show(10), n("255", 10).show(16), n("1010.1", 2).show(10), n("0.5", 10).show(2)], ["255", "FF", "10.5", ".1000"]);
        assert_eq!([n("A", 2).show(10), n("7.25", 10).negative().show(8), n("0", 10).show(16)], ["10", "-7.200", "0"]);
        assert!(["12", "1.1.1", ".", "", "1G"].iter().all(|s| Num::read(s, 2).is_err()));
    }
}
