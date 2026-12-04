//! Reading command params. Every coordinate a command takes or returns is 1-based inclusive, as
//! researchers read them on screen; this is the only place they become 0-based. So are feature and
//! site numbers (`index`, `feature`): 1 is the first. Document ids start at 1 too, and are opaque.

use bench_core::edit::Range;
use bench_core::{Record, Topology};
use serde_json::Value as J;

use crate::Result;
use crate::commands::bad;

/// A whole number `>= 0` under `key`: `None` when absent or null, an error when it is anything else
pub fn whole(cmd: &str, p: &J, key: &str) -> Result<Option<u64>> {
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    if let Some(n) = v.as_u64() {
        return Ok(Some(n));
    }
    match v.as_f64() {
        Some(f) if f.is_finite() && f >= 0.0 && f.fract() == 0.0 && f < 1.8e19 => Ok(Some(f as u64)),
        _ => Err(bad(cmd, format!("`{key}` must be a whole number of at least 0, not {v}"))),
    }
}

/// A required whole number
pub fn need_whole(cmd: &str, p: &J, key: &str) -> Result<u64> {
    whole(cmd, p, key)?.ok_or_else(|| bad(cmd, format!("`{key}` is required")))
}

/// An optional whole number that fits a `usize`
pub fn index(cmd: &str, p: &J, key: &str) -> Result<Option<usize>> {
    whole(cmd, p, key)?.map(|n| usize::try_from(n).map_err(|_| bad(cmd, format!("`{key}` {n} is too large")))).transpose()
}

/// A 1-based number of a feature or cut site (`1` is the first) under `key`: `None` when absent or
/// null, an error for `0`. Returns it 0-based, the way the model counts them.
pub fn ordinal(cmd: &str, p: &J, key: &str) -> Result<Option<usize>> {
    let Some(n) = index(cmd, p, key)? else { return Ok(None) };
    match n.checked_sub(1) {
        Some(i) => Ok(Some(i)),
        None => Err(bad(cmd, format!("`{key}` is 1-based; 1 is the first {}, not 0", counted(cmd, key)))),
    }
}

/// What a 1-based number under `key` counts, for the message about `0`
fn counted(cmd: &str, key: &str) -> &'static str {
    match key {
        "fragment" => "fragment",
        "product" => "product",
        "assembly" => "assembly",
        _ if cmd.starts_with("sanger.") => "verification",
        // feature numbers: features, and primers (which are features) by their feature number
        _ => "feature",
    }
}

/// A required [`ordinal`]
pub fn need_ordinal(cmd: &str, p: &J, key: &str) -> Result<usize> {
    ordinal(cmd, p, key)?.ok_or_else(|| bad(cmd, format!("`{key}` is required")))
}

/// A feature or site's 0-based place as commands show it: 1-based
pub fn shown(i: usize) -> usize {
    i.saturating_add(1)
}

/// An optional string; an error when present and not a string
pub fn text<'a>(cmd: &str, p: &'a J, key: &str) -> Result<Option<&'a str>> {
    match p.get(key).filter(|v| !v.is_null()) {
        None => Ok(None),
        Some(J::String(s)) => Ok(Some(s)),
        Some(v) => Err(bad(cmd, format!("`{key}` must be a string, not {v}"))),
    }
}

pub fn need_text<'a>(cmd: &str, p: &'a J, key: &str) -> Result<&'a str> {
    text(cmd, p, key)?.ok_or_else(|| bad(cmd, format!("`{key}` is required")))
}

/// An optional true/false
pub fn flag(cmd: &str, p: &J, key: &str) -> Result<Option<bool>> {
    match p.get(key).filter(|v| !v.is_null()) {
        None => Ok(None),
        Some(J::Bool(b)) => Ok(Some(*b)),
        Some(v) => Err(bad(cmd, format!("`{key}` must be true or false, not {v}"))),
    }
}

/// Bases from a string param, with spaces and line breaks (pasted text) removed. The edit itself
/// checks that they are DNA letters.
pub fn bases(cmd: &str, p: &J, key: &str) -> Result<Vec<u8>> {
    Ok(need_text(cmd, p, key)?.bytes().filter(|b| !b.is_ascii_whitespace()).collect())
}

/// A position "before 1-based base `at`": `1` is the start, `len + 1` the end. Returns it 0-based.
pub fn gap(cmd: &str, rec: &Record, p: &J, key: &str) -> Result<usize> {
    let len = rec.seq.len();
    let at = need_whole(cmd, p, key)?;
    match usize::try_from(at) {
        Ok(at) if at >= 1 && at <= len.saturating_add(1) => Ok(at - 1),
        _ => Err(bad(cmd, format!("`{key}` {at} must be 1 to {} (before base {key}; {} appends)", len.saturating_add(1), len.saturating_add(1)))),
    }
}

/// A 1-based base number, 1 to `len`. Returns it 0-based.
pub fn base(cmd: &str, rec: &Record, p: &J, key: &str) -> Result<usize> {
    base_len(cmd, rec.seq.len(), p, key)
}

fn base_len(cmd: &str, len: usize, p: &J, key: &str) -> Result<usize> {
    let n = need_whole(cmd, p, key)?;
    if len == 0 {
        return Err(bad(cmd, "the sequence is empty"));
    }
    match usize::try_from(n) {
        Ok(n) if n >= 1 && n <= len => Ok(n - 1),
        _ => Err(bad(cmd, format!("`{key}` {n} must be a base from 1 to {len}"))),
    }
}

/// `start` and `end` (1-based inclusive) as a 0-based half-open [`Range`]. On a circular sequence
/// `start > end` runs across the origin, and `start == end + 1` is the whole circle.
pub fn range(cmd: &str, rec: &Record, p: &J) -> Result<Range> {
    range_len(cmd, rec.seq.len(), rec.topology, p)
}

/// [`range`] on a sequence of `len` bases
pub fn range_len(cmd: &str, len: usize, topology: Topology, p: &J) -> Result<Range> {
    let start = base_len(cmd, len, p, "start")?;
    let end = base_len(cmd, len, p, "end")?;
    if start <= end {
        return Ok(Range { start, end: end + 1 });
    }
    if topology == Topology::Linear {
        return Err(bad(cmd, format!("`start` {} is after `end` {} on a linear sequence", start + 1, end + 1)));
    }
    if start == end + 1 {
        return Ok(Range { start: 0, end: len });
    }
    Ok(Range { start, end: end + 1 })
}

/// The bases of a range (which may run across the origin), 5' to 3' on the top strand
pub fn slice(rec: &Record, r: Range) -> Vec<u8> {
    if r.start <= r.end {
        rec.seq.get(r.start..r.end).unwrap_or_default().to_vec()
    } else {
        let mut v = rec.seq.get(r.start..).unwrap_or_default().to_vec();
        v.extend_from_slice(rec.seq.get(..r.end).unwrap_or_default());
        v
    }
}
