//! JCAMP-DX ordinate encodings for `(X++(Y..Y))` tables: AFFN (plain numbers), PAC (numbers
//! separated only by their signs) and the ASDF compressed forms SQZ (squeezed: the sign and first
//! digit folded into one letter), DIF (differences from the previous ordinate) and DUP (repeat
//! counts). Implemented from the public JCAMP-DX specification.

use crate::{NmrError, Result};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Tok {
    /// An absolute value (AFFN, PAC or SQZ).
    Abs(f64),
    /// A difference from the previous ordinate (DIF).
    Dif(f64),
    /// Total repeat count of the previous token (DUP), at least 1.
    Dup(u64),
}

fn err(line: usize, message: impl Into<String>) -> NmrError {
    NmrError::Jcamp { line, message: message.into() }
}

fn sqz_digit(c: u8) -> Option<i32> {
    match c {
        b'@' => Some(0),
        b'A'..=b'I' => Some((c - b'A') as i32 + 1),
        b'a'..=b'i' => Some(-((c - b'a') as i32 + 1)),
        _ => None,
    }
}

fn dif_digit(c: u8) -> Option<i32> {
    match c {
        b'%' => Some(0),
        b'J'..=b'R' => Some((c - b'J') as i32 + 1),
        b'j'..=b'r' => Some(-((c - b'j') as i32 + 1)),
        _ => None,
    }
}

fn dup_digit(c: u8) -> Option<u64> {
    match c {
        b'S'..=b'Z' => Some((c - b'S') as u64 + 1),
        b's' => Some(9),
        _ => None,
    }
}

/// Reads the digits (and at most one decimal point) that follow a compressed lead character.
fn tail_digits(b: &[u8], mut i: usize) -> usize {
    let mut seen_dot = false;
    while let Some(&c) = b.get(i) {
        if c.is_ascii_digit() || (c == b'.' && !seen_dot) {
            seen_dot |= c == b'.';
            i += 1;
        } else {
            break;
        }
    }
    i
}

fn parse_num(s: &str, line: usize) -> Result<f64> {
    let v: f64 = s.parse().map_err(|_| err(line, format!("bad number '{s}'")))?;
    if v.is_finite() { Ok(v) } else { Err(err(line, format!("number '{s}' is not finite"))) }
}

/// Builds a number from a compressed lead digit (with its sign) and the rest of the digits.
fn lead_value(sign_digit: i32, rest: &str, line: usize) -> Result<f64> {
    let s = format!("{}{}{rest}", if sign_digit < 0 { "-" } else { "" }, sign_digit.unsigned_abs());
    parse_num(&s, line)
}

fn tokenize(text: &str, line: usize) -> Result<Vec<Tok>> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        if c.is_ascii_whitespace() || c == b',' || c == b';' {
            i += 1;
        } else if c == b'+' || c == b'-' || c == b'.' || c.is_ascii_digit() {
            let start = i;
            if c == b'+' || c == b'-' {
                i += 1;
            }
            let mut digits = 0;
            let mut seen_dot = false;
            while let Some(&d) = b.get(i) {
                if d.is_ascii_digit() {
                    digits += 1;
                    i += 1;
                } else if d == b'.' && !seen_dot {
                    seen_dot = true;
                    i += 1;
                } else {
                    break;
                }
            }
            if digits == 0 {
                return Err(err(line, format!("'{}' is not a number", &text[start..i])));
            }
            // An exponent only when E/e is followed by a sign and a digit: a bare E/e after digits
            // is the SQZ letter for +5/-5.
            if matches!(b.get(i), Some(b'E' | b'e')) && matches!(b.get(i + 1), Some(b'+' | b'-')) && b.get(i + 2).is_some_and(|d| d.is_ascii_digit()) {
                i += 2;
                while b.get(i).is_some_and(|d| d.is_ascii_digit()) {
                    i += 1;
                }
            }
            out.push(Tok::Abs(parse_num(&text[start..i], line)?));
        } else if let Some(d) = sqz_digit(c) {
            let end = tail_digits(b, i + 1);
            out.push(Tok::Abs(lead_value(d, &text[i + 1..end], line)?));
            i = end;
        } else if let Some(d) = dif_digit(c) {
            let end = tail_digits(b, i + 1);
            out.push(Tok::Dif(lead_value(d, &text[i + 1..end], line)?));
            i = end;
        } else if let Some(d) = dup_digit(c) {
            let mut end = i + 1;
            while b.get(end).is_some_and(|d| d.is_ascii_digit()) {
                end += 1;
            }
            let count = format!("{d}{}", &text[i + 1..end]).parse::<u64>().map_err(|_| err(line, "repeat count too large"))?;
            out.push(Tok::Dup(count));
            i = end;
        } else if c == b'?' {
            return Err(err(line, "missing values ('?') are not supported"));
        } else {
            let ch = text[i..].chars().next().unwrap_or('?');
            return Err(err(line, format!("unexpected character '{ch}' in data")));
        }
    }
    Ok(out)
}

/// Decodes the lines of an `(X++(Y..Y))` table into exactly `expected` ordinates (before any
/// Y factor). Each line starts with an abscissa, which is skipped: the axis comes from the header.
/// When a line ends in DIF form, the first ordinate of the next line repeats the last one (the
/// "Y check"); it is verified and dropped.
pub(crate) fn decode_xy_table(lines: &[(usize, String)], expected: usize) -> Result<Vec<f64>> {
    let mut values: Vec<f64> = Vec::with_capacity(expected.min(1 << 16));
    let mut prev_line_dif = false;
    let mut last_line = 0;
    for (line, text) in lines {
        let line = *line;
        last_line = line;
        let toks = tokenize(text, line)?;
        let mut iter = toks.into_iter();
        match iter.next() {
            None => continue,
            Some(Tok::Abs(_)) => {}
            Some(_) => return Err(err(line, "a data line must start with an X value")),
        }
        let mut last: Option<f64> = values.last().copied();
        let mut mode: Option<Tok> = None;
        let mut checking = prev_line_dif;
        let mut ended_dif = false;
        for tok in iter {
            let produced: Vec<f64> = match tok {
                Tok::Abs(v) => {
                    mode = Some(tok);
                    vec![v]
                }
                Tok::Dif(d) => {
                    let base = last.ok_or_else(|| err(line, "DIF value with no preceding ordinate"))?;
                    mode = Some(tok);
                    vec![base + d]
                }
                Tok::Dup(n) => {
                    if n == 0 {
                        return Err(err(line, "repeat count of 0"));
                    }
                    let extra = n - 1;
                    if values.len() as u64 + extra > expected as u64 + 1 {
                        return Err(err(line, format!("repeat count {n} overruns the {expected} declared points")));
                    }
                    let base = last.ok_or_else(|| err(line, "repeat with no preceding ordinate"))?;
                    let mut v = base;
                    let mut produced = Vec::with_capacity(extra as usize);
                    for _ in 0..extra {
                        match mode {
                            Some(Tok::Dif(d)) => v += d,
                            Some(Tok::Abs(_)) => {}
                            _ => return Err(err(line, "repeat with no preceding ordinate")),
                        }
                        produced.push(v);
                    }
                    produced
                }
            };
            ended_dif = matches!(mode, Some(Tok::Dif(_)));
            for v in produced {
                if !v.is_finite() {
                    return Err(err(line, "ordinate is not finite"));
                }
                if checking {
                    checking = false;
                    let prev = values.last().copied().unwrap_or(v);
                    if (prev - v).abs() > 1e-9 * prev.abs().max(1.0) {
                        return Err(err(line, format!("Y check failed: line starts with {v}, previous line ended with {prev}")));
                    }
                    last = Some(v);
                    continue;
                }
                if values.len() >= expected {
                    return Err(err(line, format!("more ordinates than the {expected} declared points")));
                }
                values.push(v);
                last = Some(v);
            }
        }
        prev_line_dif = ended_dif;
    }
    if values.len() != expected {
        return Err(err(last_line, format!("expected {expected} ordinates, found {} (truncated data?)", values.len())));
    }
    Ok(values)
}

fn compressed(v: i64, zero: char, pos: &[u8; 9], neg: &[u8; 9]) -> String {
    let digits = v.unsigned_abs().to_string();
    let mut chars = digits.chars();
    let first = chars.next().and_then(|c| c.to_digit(10)).unwrap_or(0) as usize;
    let lead = match first {
        0 => zero,
        d if v < 0 => neg.get(d - 1).copied().map(char::from).unwrap_or(zero),
        d => pos.get(d - 1).copied().map(char::from).unwrap_or(zero),
    };
    format!("{lead}{}", chars.as_str())
}

fn sqz(v: i64) -> String {
    compressed(v, '@', b"ABCDEFGHI", b"abcdefghi")
}

fn dif(v: i64) -> String {
    compressed(v, '%', b"JKLMNOPQR", b"jklmnopqr")
}

fn dup(count: usize) -> String {
    let digits = count.to_string();
    let mut chars = digits.chars();
    let first = chars.next().and_then(|c| c.to_digit(10)).unwrap_or(1) as usize;
    let lead = b"STUVWXYZs".get(first.wrapping_sub(1)).copied().map(char::from).unwrap_or('S');
    format!("{lead}{}", chars.as_str())
}

const LINE_LEN: usize = 72;

/// Encodes integer ordinates as AFFN lines (`x(i)` gives the abscissa written at point `i`).
pub(crate) fn encode_affn(ys: &[i64], x: impl Fn(usize) -> f64) -> Vec<String> {
    let mut lines = Vec::new();
    let mut i = 0;
    while i < ys.len() {
        let mut line = format!("{}", x(i));
        while let Some(y) = ys.get(i) {
            let tok = format!(" {y}");
            if line.len() + tok.len() > LINE_LEN && line.contains(' ') {
                break;
            }
            line.push_str(&tok);
            i += 1;
        }
        lines.push(line);
    }
    lines
}

/// Encodes integer ordinates in DIF/DUP form with Y checks: every line starts with an SQZ
/// ordinate, the rest are differences, and each line after the first repeats the last ordinate of
/// the previous one. A final check line closes the table.
pub(crate) fn encode_dif(ys: &[i64], x: impl Fn(usize) -> f64) -> Vec<String> {
    let mut lines = Vec::new();
    let n = ys.len();
    let mut start = 0;
    while start < n {
        let first = ys.get(start).copied().unwrap_or(0);
        let mut line = format!("{}{}", x(start), sqz(first));
        let mut i = start + 1;
        while i < n {
            let d = ys.get(i).copied().unwrap_or(0) - ys.get(i - 1).copied().unwrap_or(0);
            let mut run = 1;
            while i + run < n && ys.get(i + run).copied().unwrap_or(0) - ys.get(i + run - 1).copied().unwrap_or(0) == d {
                run += 1;
            }
            let mut tok = dif(d);
            if run > 1 {
                tok.push_str(&dup(run));
            }
            if line.len() + tok.len() > LINE_LEN && i > start + 1 {
                break;
            }
            line.push_str(&tok);
            i += run;
        }
        lines.push(line);
        if i >= n {
            if i - 1 > start {
                // Close with a Y-check line repeating the final ordinate.
                lines.push(format!("{}{}", x(n - 1), sqz(ys.get(n - 1).copied().unwrap_or(0))));
            }
            break;
        }
        start = i - 1;
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<(usize, String)> {
        text.lines().enumerate().map(|(i, l)| (i + 1, l.to_string())).collect()
    }

    #[test]
    fn decodes_every_form() {
        // The same ten ordinates in AFFN, PAC, SQZ, DIF and DIF+DUP.
        let want = vec![1.0, 2.0, 3.0, 3.0, 2.0, 1.0, 0.0, -1.0, -2.0, -3.0];
        let forms = [
            "0 1 2 3 3 2 1 0 -1 -2 -3",
            "0+1+2+3+3+2+1+0-1-2-3",
            "0ABCCBA@abc",
            "0AJJ%jjjjjj",
            "0AJT%jX",
            "0 1 2 3 3 2\n5 1 0 -1 -2 -3",
            "0AJJ%j\n4BjjT\n7ajj",
        ];
        for f in forms {
            assert_eq!(decode_xy_table(&lines(f), 10).unwrap(), want, "form {f}");
        }
    }

    #[test]
    fn multi_digit_and_decimal_values() {
        assert_eq!(decode_xy_table(&lines("0A23j45K0"), 3).unwrap(), vec![123.0, -22.0, -2.0]);
        assert_eq!(decode_xy_table(&lines("0 1.5E+02 -2.5e-1 .5"), 3).unwrap(), vec![150.0, -0.25, 0.5]);
        // A bare E after digits is SQZ +5, not an exponent.
        assert_eq!(decode_xy_table(&lines("0 12E3"), 2).unwrap(), vec![12.0, 53.0]);
    }

    #[test]
    fn rejects_garbage() {
        for (text, n) in [
            ("0 1 2 3", 4),       // truncated
            ("0 1 2 3", 2),       // too many
            ("0 J", 1),           // DIF with no base
            ("0 AS999999999", 3), // runaway repeat
            ("0 A S0", 1),
            ("0 1 # 2", 2),
            ("0 1 ? 2", 3),
            ("J 1 2", 2),
            ("0 1e400", 1),
            ("0 AJJ\n2 D", 3), // Y check mismatch
            ("0 - 1", 1),
        ] {
            assert!(decode_xy_table(&lines(text), n).is_err(), "should reject {text:?}");
        }
    }

    #[test]
    fn encoders_round_trip() {
        let ys: Vec<i64> = (0..500).map(|i| ((i as f64 * 0.37).sin() * 1e6) as i64 + if i % 50 < 10 { 7 } else { 0 }).collect();
        let mut flat = vec![0i64; 40];
        flat.extend(ys.iter());
        flat.extend([5, 5, 5, 5, -1_000_000_000, 0]);
        for data in [ys, flat] {
            let x = |i: usize| i as f64 * 0.5;
            for encoded in [encode_affn(&data, x), encode_dif(&data, x)] {
                assert!(encoded.iter().all(|l| l.len() <= 90));
                let numbered: Vec<(usize, String)> = encoded.into_iter().enumerate().collect();
                let back = decode_xy_table(&numbered, data.len()).unwrap();
                assert_eq!(back, data.iter().map(|&v| v as f64).collect::<Vec<_>>());
            }
        }
        assert_eq!(sqz(-305), "c05");
        assert_eq!(dif(0), "%");
        assert_eq!(dup(12), "S2");
    }
}
