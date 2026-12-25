//! The units, and how one becomes another.

/// A unit: symbol, English name, and how to reach the base unit of its kind:
/// base = value * factor + offset.
pub struct Unit {
    pub sym: &'static str,
    pub name: &'static str,
    pub factor: f64,
    pub offset: f64,
}

const fn u(sym: &'static str, name: &'static str, factor: f64) -> Unit {
    Unit { sym, name, factor, offset: 0.0 }
}

pub struct Kind {
    pub name: &'static str,
    pub units: &'static [Unit],
}

// Exact definitions (SI, NIST Handbook 44 appendix C) where there is one.
pub const KINDS: [Kind; 8] = [
    Kind {
        name: "Length",
        units: &[
            u("mm", "millimetre", 0.001),
            u("cm", "centimetre", 0.01),
            u("m", "metre", 1.0),
            u("km", "kilometre", 1000.0),
            u("in", "inch", 0.0254),
            u("ft", "foot", 0.3048),
            u("yd", "yard", 0.9144),
            u("mi", "mile", 1609.344),
            u("nmi", "nautical mile", 1852.0),
            u("wa", "wa (Thai, 2 m)", 2.0),
        ],
    },
    Kind {
        name: "Mass",
        units: &[
            u("mg", "milligram", 1e-6),
            u("g", "gram", 0.001),
            u("kg", "kilogram", 1.0),
            u("t", "tonne", 1000.0),
            u("oz", "ounce", 0.028349523125),
            u("lb", "pound", 0.45359237),
            u("st", "stone", 6.35029318),
            u("baht", "baht (gold, 15.244 g)", 0.015244),
        ],
    },
    Kind {
        name: "Temperature",
        units: &[
            Unit { sym: "C", name: "degree Celsius", factor: 1.0, offset: 273.15 },
            Unit { sym: "F", name: "degree Fahrenheit", factor: 5.0 / 9.0, offset: 273.15 - 32.0 * 5.0 / 9.0 },
            u("K", "kelvin", 1.0),
        ],
    },
    Kind {
        name: "Volume",
        units: &[
            u("ml", "millilitre", 1e-6),
            u("l", "litre", 0.001),
            u("m3", "cubic metre", 1.0),
            u("tsp", "teaspoon (US)", 4.92892159375e-6),
            u("tbsp", "tablespoon (US)", 1.478676478125e-5),
            u("cup", "cup (US)", 2.365882365e-4),
            u("gal", "gallon (US)", 3.785411784e-3),
            u("galuk", "gallon (UK)", 4.54609e-3),
        ],
    },
    Kind {
        name: "Area",
        units: &[
            u("cm2", "square centimetre", 1e-4),
            u("m2", "square metre", 1.0),
            u("km2", "square kilometre", 1e6),
            u("ha", "hectare", 1e4),
            u("ac", "acre", 4046.8564224),
            u("ft2", "square foot", 0.09290304),
            u("rai", "rai (Thai, 1600 m²)", 1600.0),
            u("ngan", "ngan (Thai, 400 m²)", 400.0),
            u("tw", "square wa (Thai, 4 m²)", 4.0),
        ],
    },
    Kind {
        name: "Speed",
        units: &[
            u("m/s", "metre per second", 1.0),
            u("km/h", "kilometre per hour", 1.0 / 3.6),
            u("mph", "mile per hour", 0.44704),
            u("kn", "knot", 1852.0 / 3600.0),
        ],
    },
    Kind {
        name: "Data",
        units: &[
            u("B", "byte", 1.0),
            u("kB", "kilobyte (1000 B)", 1e3),
            u("MB", "megabyte", 1e6),
            u("GB", "gigabyte", 1e9),
            u("KiB", "kibibyte (1024 B)", 1024.0),
            u("MiB", "mebibyte", 1048576.0),
            u("GiB", "gibibyte", 1073741824.0),
            u("bit", "bit", 0.125),
        ],
    },
    Kind {
        name: "Time",
        units: &[
            u("s", "second", 1.0),
            u("min", "minute", 60.0),
            u("h", "hour", 3600.0),
            u("d", "day", 86400.0),
            u("wk", "week", 604800.0),
            u("yr", "year (365.25 d)", 31557600.0),
        ],
    },
];

/// Find a unit by symbol (exact, then case-insensitive): (kind, unit).
pub fn find(sym: &str) -> Option<(usize, usize)> {
    let exact = KINDS.iter().enumerate().find_map(|(k, kind)| kind.units.iter().position(|u| u.sym == sym).map(|i| (k, i)));
    exact.or_else(|| KINDS.iter().enumerate().find_map(|(k, kind)| kind.units.iter().position(|u| u.sym.eq_ignore_ascii_case(sym)).map(|i| (k, i))))
}

/// Parse a value typed by a person: digits, one `.` or `,` as the decimal
/// mark, an optional sign and exponent; spaces and `_` between digit groups.
pub fn parse_value(s: &str) -> Result<f64, String> {
    let t: String = s.trim().chars().filter(|c| *c != ' ' && *c != '_').map(|c| if c == ',' { '.' } else { c }).collect();
    if t.is_empty() || t.len() > 40 {
        return Err(String::from("not a number"));
    }
    if !t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')) {
        return Err(String::from("not a number"));
    }
    let v: f64 = t.parse().map_err(|_| String::from("not a number"))?;
    if !v.is_finite() {
        return Err(String::from("too large"));
    }
    Ok(v)
}

/// Convert, refusing different kinds and results that are not finite or
/// below absolute zero.
pub fn convert(v: f64, kind: usize, from: usize, to: usize) -> Result<f64, String> {
    let (a, b) = (&KINDS[kind].units[from], &KINDS[kind].units[to]);
    let base = v * a.factor + a.offset;
    if KINDS[kind].name == "Temperature" && base < -1e-9 {
        return Err(String::from("below absolute zero"));
    }
    let r = (base - b.offset) / b.factor;
    if !r.is_finite() {
        return Err(String::from("too large"));
    }
    Ok(r)
}

/// Up to 10 significant digits without trailing zeros.
pub fn show(v: f64) -> String {
    let a = if v < 0.0 { -v } else { v };
    if a != 0.0 && !(1e-6..1e15).contains(&a) {
        return format!("{v:.6e}");
    }
    let mut digits = 10i32;
    let mut m = a;
    while m >= 10.0 && digits > 0 {
        m /= 10.0;
        digits -= 1;
    }
    let mut s = format!("{:.*}", digits.max(0) as usize, v);
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" { String::from("0") } else { s }
}

pub fn run(args: &[String]) -> i32 {
    if args.len() != 3 {
        println!("usage: units VALUE FROM TO   (e.g. units 10 km mi)");
        return 2;
    }
    let r = parse_value(&args[0]).and_then(|v| {
        let (k1, f) = find(&args[1]).ok_or_else(|| format!("unknown unit \"{}\"", args[1]))?;
        let (k2, t) = find(&args[2]).ok_or_else(|| format!("unknown unit \"{}\"", args[2]))?;
        if k1 != k2 {
            return Err(format!("cannot convert {} to {}", KINDS[k1].name.to_lowercase(), KINDS[k2].name.to_lowercase()));
        }
        convert(v, k1, f, t).map(|r| (r, KINDS[k1].units[f].sym, KINDS[k1].units[t].sym))
    });
    match r {
        Ok((v, a, b)) => {
            let line = format!("{} {a} = {} {b}", show(parse_value(&args[0]).unwrap_or(0.0)), show(v));
            println!("{line}");
            crate::log(&line);
            0
        }
        Err(e) => {
            println!("units: {e}");
            crate::log(&format!("refused \"{} {} {}\": {e}", args[0], args[1], args[2]));
            1
        }
    }
}

/// Units whose symbol or name, in English or in the language of the system, holds some words.
pub fn search(words: &str, local: impl Fn(&'static str) -> &'static str) -> Vec<(usize, usize)> {
    let words = words.trim().to_lowercase();
    let mut found = Vec::new();
    for (k, kind) in KINDS.iter().enumerate() {
        for (i, u) in kind.units.iter().enumerate() {
            let rank = if u.sym.to_lowercase() == words {
                0
            } else if [u.name, local(u.name)].iter().any(|n| n.to_lowercase().starts_with(&words)) {
                1
            } else if [u.sym, u.name, local(u.name), kind.name, local(kind.name)].iter().any(|n| n.to_lowercase().contains(&words)) {
                2
            } else {
                continue;
            };
            found.push((rank, (k, i)));
        }
    }
    found.sort();
    found.into_iter().map(|f| f.1).collect()
}

/// The favorites as they are kept in a file: two symbols in a line. Others are left out.
pub fn read_pairs(text: &str) -> Vec<(usize, usize, usize)> {
    let pair = |l: &str| {
        let (a, b) = l.trim().split_once(' ')?;
        let ((k, from), (other, to)) = (find(a)?, find(b)?);
        (k == other).then_some((k, from, to))
    };
    text.lines().filter_map(pair).take(24).collect()
}

pub fn write_pairs(pairs: &[(usize, usize, usize)]) -> String {
    pairs.iter().map(|&(k, a, b)| format!("{} {}\n", KINDS[k].units[a].sym, KINDS[k].units[b].sym)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(v: f64, from: &str, to: &str) -> Result<String, String> {
        let ((k, a), (_, b)) = (find(from).expect("a unit"), find(to).expect("a unit"));
        convert(v, k, a, b).map(show)
    }

    #[test]
    fn known_values() {
        for (v, a, b, r) in [
            (10.0, "km", "mi", "6.2137119224"),
            (100.0, "C", "F", "212"),
            (-40.0, "F", "C", "-40"),
            (1.0, "rai", "m2", "1600"),
            (1.0, "GiB", "MB", "1073.741824"),
            (0.0, "m", "km", "0"),
        ] {
            assert_eq!(ask(v, a, b).as_deref(), Ok(r), "{v} {a} {b}");
        }
        assert_eq!(ask(-500.0, "C", "K"), Err("below absolute zero".into()));
    }

    #[test]
    fn values_as_people_type_them() {
        assert_eq!((parse_value("1 000,5"), parse_value("-2e3")), (Ok(1000.5), Ok(-2000.0)));
        assert!(["", "abc", "1.2.3", "inf", "1e999"].iter().all(|s| parse_value(s).is_err()));
    }

    #[test]
    fn units_are_found_by_symbol_and_name() {
        assert_eq!(search("km", |s| s)[0], find("km").expect("km"));
        assert_eq!(search(" Inch", |s| s)[0], find("in").expect("in"));
        assert!(search("no such unit", |s| s).is_empty());
    }

    #[test]
    fn favorites_survive_nonsense() {
        let p = read_pairs("km mi\nkg km\nx\nC F\n");
        assert_eq!(write_pairs(&p), "km mi\nC F\n");
    }
}
