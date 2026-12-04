//! Undo history: whole-`Record` snapshots, per document.
//!
//! A document keeps at most [`MAX_STEPS`] undo steps; the session keeps at most [`MAX_BYTES`] of
//! snapshots across every document (see `Session::enforce_undo_cap`). Copying a 5 Mb record takes
//! about a millisecond, so snapshots stay simple; the byte cap is what keeps a genome's history
//! from filling memory.

use std::collections::VecDeque;

use bench_core::Record;

/// Undo steps kept per document
pub const MAX_STEPS: usize = 200;
/// Bytes of snapshots kept across the whole session
pub const MAX_BYTES: usize = 256 << 20;

#[derive(Debug, Clone)]
struct Snap {
    rec: Record,
    bytes: usize,
    /// When it was taken (session-wide clock), to drop the oldest first
    clock: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Undo {
    past: VecDeque<Snap>,
    /// Redo steps, the next one last
    future: Vec<Snap>,
    bytes: usize,
}

impl Undo {
    /// Record the state before a change. Clears the redo steps; drops the oldest step past [`MAX_STEPS`].
    pub fn push(&mut self, rec: Record, clock: u64) {
        for s in self.future.drain(..) {
            self.bytes = self.bytes.saturating_sub(s.bytes);
        }
        let bytes = record_bytes(&rec);
        self.bytes = self.bytes.saturating_add(bytes);
        self.past.push_back(Snap { rec, bytes, clock });
        while self.past.len() > MAX_STEPS {
            self.drop_oldest();
        }
    }

    /// Step back: returns the record to restore, keeping `current` for redo
    pub fn undo(&mut self, current: Record, clock: u64) -> Option<Record> {
        let snap = self.past.pop_back()?;
        self.bytes = self.bytes.saturating_sub(snap.bytes);
        let bytes = record_bytes(&current);
        self.bytes = self.bytes.saturating_add(bytes);
        self.future.push(Snap { rec: current, bytes, clock });
        Some(snap.rec)
    }

    /// Step forward again: returns the record to restore, keeping `current` for undo
    pub fn redo(&mut self, current: Record, clock: u64) -> Option<Record> {
        let snap = self.future.pop()?;
        self.bytes = self.bytes.saturating_sub(snap.bytes);
        let bytes = record_bytes(&current);
        self.bytes = self.bytes.saturating_add(bytes);
        self.past.push_back(Snap { rec: current, bytes, clock });
        Some(snap.rec)
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn steps(&self) -> (usize, usize) {
        (self.past.len(), self.future.len())
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// When the oldest undo step was taken
    pub fn oldest_clock(&self) -> Option<u64> {
        self.past.front().map(|s| s.clock)
    }

    /// Forget the oldest undo step
    pub fn drop_oldest(&mut self) -> bool {
        match self.past.pop_front() {
            Some(s) => {
                self.bytes = self.bytes.saturating_sub(s.bytes);
                true
            }
            None => false,
        }
    }

    /// Forget the redo step furthest from now (the bottom of the redo stack)
    pub fn drop_furthest_redo(&mut self) -> bool {
        if self.future.is_empty() {
            return false;
        }
        let s = self.future.remove(0);
        self.bytes = self.bytes.saturating_sub(s.bytes);
        true
    }
}

/// Memory held by a record, roughly: its bytes plus the size of each container
pub fn record_bytes(r: &Record) -> usize {
    use std::mem::size_of;
    let strings =
        |v: &[(String, String)]| v.iter().fold(0usize, |n, (a, b)| n.saturating_add(a.len()).saturating_add(b.len()).saturating_add(2 * size_of::<String>()));
    let features = r.features.iter().fold(0usize, |n, f| {
        let q = f.qualifiers.iter().fold(0usize, |n, q| {
            n.saturating_add(q.key.len()).saturating_add(q.value.as_ref().map_or(0, String::len)).saturating_add(size_of::<bench_core::Qualifier>())
        });
        n.saturating_add(size_of::<bench_core::Feature>())
            .saturating_add(f.kind.len())
            .saturating_add(f.location.spans.len().saturating_mul(size_of::<bench_core::Span>()))
            .saturating_add(f.location.verbatim.as_ref().map_or(0, String::len))
            .saturating_add(q)
    });
    size_of::<Record>()
        .saturating_add(r.seq.len())
        .saturating_add(r.name.len())
        .saturating_add(r.header.locus_name.len())
        .saturating_add(r.header.locus_rest.len())
        .saturating_add(strings(&r.header.blocks))
        .saturating_add(features)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(n: usize) -> Record {
        Record { seq: vec![b'A'; n], ..Record::default() }
    }

    #[test]
    fn undo_redo_and_a_new_edit_clears_redo() {
        let mut u = Undo::default();
        u.push(rec(1), 1);
        u.push(rec(2), 2);
        let back = u.undo(rec(3), 3);
        assert_eq!(back.map(|r| r.seq.len()), Some(2));
        assert!(u.can_redo());
        u.push(rec(2), 4);
        assert!(!u.can_redo());
        assert_eq!(u.steps(), (2, 0));
        assert_eq!(u.bytes(), record_bytes(&rec(1)) + record_bytes(&rec(2)));
    }

    #[test]
    fn steps_are_capped() {
        let mut u = Undo::default();
        for i in 0..MAX_STEPS + 10 {
            u.push(rec(i), i as u64);
        }
        assert_eq!(u.steps().0, MAX_STEPS);
        assert_eq!(u.oldest_clock(), Some(10));
    }
}
