//! The record of how a construct was made (S3 spec §3.6).
//!
//! A history lives in the record itself, as a GenBank `COMMENT` block of one line per step, so it
//! saves and reopens with the file and a researcher reading the file in another tool can still
//! read it:
//!
//! ```text
//! COMMENT     LifeCraft construct history 1
//!             1 pcr parent="pBR322" fp="9f86d081" region=86..1276 fwd="tetF" rev="tetR"
//!             2 digest parent="pUC19" fp="2c26b46b" enzymes="EcoRI,HindIII" fragment=2 of=3
//!             3 ligate ends="AATT,AGCT" result=circular len=3878 parts="step 2, step 1"
//! ```
//!
//! Three rules hold this together:
//!
//! - **A step line is never wrapped.** The GenBank writer keeps header lines as they are, so a
//!   line of one step survives a save. A line that would not fit [`MAX_LINE`] is an error at write
//!   time, which is why no sequence is ever stored in a step: only names, coordinates and lengths.
//! - **A step refers to another step by index, never by the number on the line.** [`Step::refs`]
//!   holds 0-based indices into the step list and the renderer turns them into the numbers of the
//!   block it is writing, so copying a parent's steps in ([`History::adopt`]) or dropping the
//!   oldest ones cannot leave a reference pointing at the wrong step. A copied run carries the
//!   parent's fingerprint in a `from` key, so two fragments of one parent bring it in once.
//! - **The parser never fails.** A line it cannot read becomes a [`StepKind::Unknown`] step
//!   holding the raw text, so a hand-edited file still opens and keeps what it said.
//!
//! The oldest steps are dropped when the history passes [`MAX_STEPS`] or [`MAX_HISTORY_BYTES`].
//! One step at the front then says how many are gone (`… 37 earlier steps dropped`), it keeps its
//! place in the numbering, and references into the dropped steps point at it, so a reference never
//! names the wrong step.
//!
//! Only a document that already carries a history block records an edit: see
//! [`History::has_block`]. Nothing here writes a block into a file LifeCraft did not make.

use crate::BioError;
use crate::iupac::revcomp;
use bench_core::{Record, Topology};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;

/// The first line of the block, and how a history block is recognised
pub const HISTORY_HEADER: &str = "LifeCraft construct history 1";
/// The most steps a history keeps; older ones become one dropped-count line
pub const MAX_STEPS: usize = 500;
/// The most bytes the written block may take; older steps are dropped to fit
pub const MAX_HISTORY_BYTES: usize = 64 * 1024;
/// The longest line the block may hold, the 12-column GenBank indent included
pub const MAX_LINE: usize = 200;

/// The keyword of the block the history lives in
const COMMENT: &str = "COMMENT";
/// Where a GenBank header block's continuation lines start
const INDENT: usize = 12;
/// The marker key in `bench_core::Header::blocks` that says where the feature table was
const FEATURES_MARK: &str = "FEATURES";
/// The key of the one step that says how many older steps were dropped
const DROPPED: &str = "dropped";
/// The key that holds the text of a line nobody could read
const RAW: &str = "raw";
/// The key the renderer writes [`Step::refs`] into; it is not kept in [`Step::keys`]
const PARTS: &str = "parts";
/// The key that tags the first step of a run [`History::adopt`] copied in, with the fingerprint of
/// the parent it came from
const FROM: &str = "from";

/// What a step did
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepKind {
    Pcr,
    Digest,
    Ligate,
    Gibson,
    GoldenGate,
    /// Arms designed onto a fragment so a Gibson can join it (`clone.overlaps`)
    Overlaps,
    Edit,
    /// A Sanger read checked against this construct and recorded on purpose (`sanger.record`); it
    /// says nothing about the molecule's bases or ends
    Verify,
    /// A line the parser could not read, or a step a later version of LifeCraft wrote
    Unknown,
}

impl StepKind {
    /// The one word that names this kind in the block
    pub fn word(self) -> &'static str {
        match self {
            StepKind::Pcr => "pcr",
            StepKind::Digest => "digest",
            StepKind::Ligate => "ligate",
            StepKind::Gibson => "gibson",
            StepKind::GoldenGate => "goldengate",
            StepKind::Overlaps => "overlaps",
            StepKind::Edit => "edit",
            StepKind::Verify => "verify",
            StepKind::Unknown => "unknown",
        }
    }

    fn from_word(word: &str) -> Option<StepKind> {
        [
            StepKind::Pcr,
            StepKind::Digest,
            StepKind::Ligate,
            StepKind::Gibson,
            StepKind::GoldenGate,
            StepKind::Overlaps,
            StepKind::Edit,
            StepKind::Verify,
            StepKind::Unknown,
        ]
        .into_iter()
        .find(|k| k.word() == word)
    }
}

/// One step of a construct's history: what it did, what it says, and which earlier steps it used.
///
/// `refs` are 0-based indices into the step list of the [`History`] that holds this step. They are
/// written as `parts="step 2, step 1"`, with the numbers of the block being written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub kind: StepKind,
    pub keys: Vec<(String, String)>,
    pub refs: Vec<usize>,
}

impl Step {
    /// A line nobody could read, kept as it was written
    pub fn raw(text: &str) -> Step {
        Step { kind: StepKind::Unknown, keys: vec![(RAW.to_string(), one_line(text))], refs: Vec::new() }
    }

    /// The one step that stands for the older steps a cap dropped
    pub fn dropped(count: usize) -> Step {
        Step { kind: StepKind::Unknown, keys: vec![(DROPPED.to_string(), count.to_string())], refs: Vec::new() }
    }

    /// How many older steps this step stands for, if it is the dropped-count step
    pub fn dropped_count(&self) -> Option<usize> {
        if self.kind != StepKind::Unknown {
            return None;
        }
        match self.keys.as_slice() {
            [(key, value)] if key == DROPPED => value.parse().ok(),
            _ => None,
        }
    }
}

/// Every step that made a construct, oldest first
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    pub steps: Vec<Step>,
}

impl History {
    /// Read it from a record's `COMMENT` blocks. A line that cannot be read becomes
    /// [`StepKind::Unknown`] holding its raw text. Never fails.
    pub fn of_record(rec: &Record) -> History {
        let mut steps: Vec<Step> = Vec::new();
        for (_, value) in rec.header.blocks.iter().filter(|b| is_history(b)) {
            for line in value.lines().skip(1) {
                let line = line.trim_ascii();
                if line.is_empty() {
                    continue;
                }
                steps.push(parse_line(line, steps.len().saturating_add(1)));
            }
        }
        History { steps }
    }

    /// Does this record already carry a history block? Only then does an edit record itself: a
    /// file LifeCraft did not make never gets a history block written into it by an edit.
    pub fn has_block(rec: &Record) -> bool {
        rec.header.blocks.iter().any(is_history)
    }

    /// Write it into the record's header, replacing the block it owns and leaving every other
    /// comment alone. `Err` if a rendered line would be longer than [`MAX_LINE`]; the record is
    /// not touched then.
    pub fn write_to(&self, rec: &mut Record) -> Result<(), BioError> {
        let lines = self.lines();
        for line in &lines {
            let len = line.chars().count().saturating_add(INDENT);
            if len > MAX_LINE {
                return Err(BioError::HistoryLineTooLong { len, max: MAX_LINE });
            }
        }
        let mut value = String::from(HISTORY_HEADER);
        for line in &lines {
            value.push('\n');
            value.push_str(line);
        }

        let mut mine = None;
        let mut i = 0;
        while i < rec.header.blocks.len() {
            match rec.header.blocks.get(i) {
                Some(block) if is_history(block) && mine.is_none() => {
                    mine = Some(i);
                    i = i.saturating_add(1);
                }
                // a second history block: this one block is all of the history
                Some(block) if is_history(block) => {
                    rec.header.blocks.remove(i);
                }
                _ => i = i.saturating_add(1),
            }
        }
        match mine.and_then(|i| rec.header.blocks.get_mut(i)) {
            Some(block) => block.1 = value,
            // before the feature table, so it reads as part of the header
            None => {
                let at = rec.header.blocks.iter().position(|(k, _)| k == FEATURES_MARK).unwrap_or(rec.header.blocks.len());
                rec.header.blocks.insert(at, (COMMENT.to_string(), value));
            }
        }
        Ok(())
    }

    /// Copy a parent's steps in, renumbering its references so a step that said "step 1" in the
    /// parent still points at the same step here.
    ///
    /// `parent_fp` is the parent's [`fingerprint`], and the first copied step is tagged with it
    /// (`from="9f86d081"`), so two fragments of one parent bring their shared steps in once. An
    /// **empty** `parent_fp` is no key at all: it is never written and never matches, because two
    /// parents nobody has fingerprinted are not the same parent. If the cap later drops the tagged
    /// step, the run can be copied in again; the dropped-count step says steps are missing, which
    /// is why that is not a history that lies. A parent that kept nothing but its dropped count
    /// brings that count in and no steps.
    pub fn adopt(&mut self, parent_fp: &str, parent: &History) {
        if parent.steps.is_empty() || self.already_adopted(parent_fp) {
            return;
        }
        // the dropped-count step has no room for a key, and a step that already carries a `from`
        // carries a grandparent's: overwriting it would let that run be copied in a second time.
        // A construct built from a construct is the ordinary case, so both tags stay.
        let tag = parent.steps.iter().position(|s| s.dropped_count().is_none() && !s.keys.iter().any(|(k, _)| k == FROM));
        let Some(tag) = tag else {
            // the parent kept nothing but a count of what it lost: there is no step to copy, only
            // the knowledge that steps are missing
            self.note_dropped(parent.steps.iter().filter_map(Step::dropped_count).fold(0, usize::saturating_add));
            return;
        };
        let base = self.steps.len();
        for (i, step) in parent.steps.iter().enumerate() {
            let mut step = step.clone();
            step.refs = step.refs.iter().map(|r| r.saturating_add(base)).collect();
            if i == tag && !parent_fp.is_empty() {
                step.keys.push((FROM.to_string(), parent_fp.to_string()));
            }
            self.steps.push(step);
        }
        self.enforce_caps();
    }

    /// Add a step. Caps the history at [`MAX_STEPS`] steps and [`MAX_HISTORY_BYTES`], turning the
    /// oldest steps into one dropped-count step.
    pub fn push(&mut self, step: Step) {
        self.steps.push(step);
        self.enforce_caps();
    }

    /// The step lines of the block, without the header line and without the GenBank indent
    fn lines(&self) -> Vec<String> {
        self.steps.iter().enumerate().map(|(i, s)| render(s, i.saturating_add(1))).collect()
    }

    /// Is a run of steps from this parent already in here? Keyed on the parent's fingerprint, so
    /// two parents that happen to have the same history are still two parents.
    fn already_adopted(&self, parent_fp: &str) -> bool {
        !parent_fp.is_empty() && self.steps.iter().any(|s| s.keys.iter().any(|(k, v)| k == FROM && v == parent_fp))
    }

    /// Say that `count` steps this history never held are missing, without losing a step to make
    /// room for the count
    fn note_dropped(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        match self.steps.first().and_then(Step::dropped_count) {
            Some(counted) => {
                if let Some(first) = self.steps.first_mut() {
                    *first = Step::dropped(counted.saturating_add(count));
                }
            }
            None => {
                self.steps.insert(0, Step::dropped(count));
                for step in &mut self.steps {
                    for r in &mut step.refs {
                        *r = r.saturating_add(1);
                    }
                }
                self.enforce_caps();
            }
        }
    }

    fn enforce_caps(&mut self) {
        while self.steps.len() > MAX_STEPS || self.rendered_bytes() > MAX_HISTORY_BYTES {
            if !self.drop_oldest() {
                return;
            }
        }
    }

    /// How many bytes the written block takes, the keyword column and the newlines included
    fn rendered_bytes(&self) -> usize {
        self.lines().iter().fold(HISTORY_HEADER.len().saturating_add(INDENT).saturating_add(1), |sum, line| {
            sum.saturating_add(line.len()).saturating_add(INDENT).saturating_add(1)
        })
    }

    /// Drop the oldest step and say so in the dropped-count step at the front, which is made
    /// first if it is not there yet. References into the dropped steps point at that step, which
    /// says the step is gone rather than naming the wrong one. False when there is nothing left to
    /// drop.
    fn drop_oldest(&mut self) -> bool {
        if self.steps.first().and_then(Step::dropped_count).is_none() {
            // the oldest step becomes the dropped-count step, so the count has somewhere to live
            let Some(first) = self.steps.first_mut() else {
                return false;
            };
            *first = Step::dropped(1);
            return true;
        }
        // a dropped-count step an adopted parent brought in folds into the one at the front, count
        // and all, so no history says a smaller number than the steps it really lost
        let folded = self.steps.iter().skip(1).position(|s| s.dropped_count().is_some()).map(|i| i.saturating_add(1));
        self.swallow(folded.unwrap_or(1))
    }

    /// Take the step at `at` out, add what it stood for to the dropped-count step at the front,
    /// and renumber: a reference to it now points at that step. `at` must be 1 or more, and the
    /// front must already be the dropped-count step.
    fn swallow(&mut self, at: usize) -> bool {
        if at == 0 || at >= self.steps.len() {
            return false;
        }
        let stood_for = self.steps.remove(at).dropped_count().unwrap_or(1);
        for step in &mut self.steps {
            for r in &mut step.refs {
                *r = match (*r).cmp(&at) {
                    Ordering::Less => *r,
                    Ordering::Equal => 0,
                    Ordering::Greater => r.saturating_sub(1),
                };
            }
        }
        let counted = self.steps.first().and_then(Step::dropped_count).unwrap_or(0);
        if let Some(first) = self.steps.first_mut() {
            *first = Step::dropped(counted.saturating_add(stood_for));
        }
        true
    }
}

/// The first 8 hex digits of the SHA-256 of the sequence, upper-case: for a circular record of the
/// lexicographically smallest rotation of the sequence and of its reverse complement, so moving a
/// plasmid's origin or flipping it does not look like a different plasmid, while a changed base
/// does.
pub fn fingerprint(seq: &[u8], topology: Topology) -> String {
    let upper = seq.to_ascii_uppercase();
    let mut hasher = Sha256::new();
    match topology {
        Topology::Linear => hasher.update(&upper),
        Topology::Circular => {
            let flipped = revcomp(&upper);
            let a = least_rotation(&upper);
            let b = least_rotation(&flipped);
            let (seq, from) = match rotation_cmp(&upper, a, &flipped, b) {
                Ordering::Greater => (&flipped, b),
                _ => (&upper, a),
            };
            hasher.update(seq.get(from..).unwrap_or_default());
            hasher.update(seq.get(..from).unwrap_or_default());
        }
    }
    hasher.finalize().iter().take(4).map(|b| format!("{b:02x}")).collect()
}

/// Where the lexicographically smallest rotation of `s` starts, in linear time: Duval's algorithm
/// for the Lyndon factorization, used as cp-algorithms' "smallest cyclic shift" uses it
/// (<https://cp-algorithms.com/string/lyndon_factorization.html>). Comparing every rotation would
/// be O(n²) and would hang on the 4.6 Mb E. coli genome.
fn least_rotation(s: &[u8]) -> usize {
    let n = s.len();
    if n == 0 {
        return 0;
    }
    let twice = n.saturating_mul(2);
    let at = |i: usize| s.get(i % n).copied().unwrap_or_default();
    let mut i = 0;
    let mut start = 0;
    while i < n {
        start = i;
        let mut j = i.saturating_add(1);
        let mut k = i;
        while j < twice && at(k) <= at(j) {
            k = if at(k) < at(j) { i } else { k.saturating_add(1) };
            j = j.saturating_add(1);
        }
        let step = j.saturating_sub(k).max(1);
        while i <= k {
            i = i.saturating_add(step);
        }
    }
    start
}

/// Compare the rotation of `a` that starts at `from_a` with the rotation of `b` that starts at
/// `from_b`, without building either
fn rotation_cmp(a: &[u8], from_a: usize, b: &[u8], from_b: usize) -> Ordering {
    for t in 0..a.len().min(b.len()) {
        let x = a.get(from_a.saturating_add(t) % a.len().max(1));
        let y = b.get(from_b.saturating_add(t) % b.len().max(1));
        match x.cmp(&y) {
            Ordering::Equal => {}
            other => return other,
        }
    }
    a.len().cmp(&b.len())
}

fn is_history(block: &(String, String)) -> bool {
    block.0 == COMMENT && block.1.lines().next().map(str::trim_ascii) == Some(HISTORY_HEADER)
}

/// One step as its line. `number` is the step's own 1-based number in the block, which is its
/// index in the step list plus one, so a reference to index `r` is written `step r+1`.
fn render(step: &Step, number: usize) -> String {
    if let Some(count) = step.dropped_count() {
        return format!("… {count} earlier steps dropped");
    }
    if let (StepKind::Unknown, [(key, text)]) = (step.kind, step.keys.as_slice())
        && key == RAW
    {
        return one_line(text);
    }
    let mut out = format!("{number} {}", step.kind.word());
    for (key, value) in &step.keys {
        out.push(' ');
        out.push_str(&key_text(key));
        out.push('=');
        out.push_str(&value_text(value));
    }
    // a reference to this step or to a later one is one nobody could follow, so it is not written
    let parts: Vec<String> = step.refs.iter().filter(|&&r| r.saturating_add(1) < number).map(|r| format!("step {}", r.saturating_add(1))).collect();
    if !parts.is_empty() {
        out.push_str(&format!(" {PARTS}=\"{}\"", parts.join(", ")));
    }
    out
}

/// A key holds letters, digits and `_`; anything else becomes `_`
fn key_text(key: &str) -> String {
    let text: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    if text.is_empty() { "key".to_string() } else { text }
}

/// A value holds no `"` and no newline; anything else becomes `_`. It is written bare when it is a
/// plain number or one lower-case word, as the spec's example block writes it, and quoted
/// otherwise.
fn value_text(value: &str) -> String {
    let text: String = one_line(value).chars().map(|c| if c == '"' { '_' } else { c }).collect();
    let digits = text.starts_with(|c: char| c.is_ascii_digit()) && text.chars().all(|c| c.is_ascii_digit() || c == '.' || c == '+' || c == '-');
    let word = text.chars().all(|c| c.is_ascii_lowercase());
    if !text.is_empty() && (digits || word) { text } else { format!("\"{text}\"") }
}

/// Every control character, a newline and a tab included, becomes `_`, so one step stays one line
fn one_line(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { '_' } else { c }).collect()
}

fn parse_line(line: &str, number: usize) -> Step {
    if let Some(count) = dropped_line(line) {
        return Step::dropped(count);
    }
    read_step(line, number).unwrap_or_else(|| Step::raw(line))
}

/// `… 37 earlier steps dropped`
fn dropped_line(line: &str) -> Option<usize> {
    let rest = line.strip_prefix('…').or_else(|| line.strip_prefix("..."))?;
    rest.trim_ascii().strip_suffix("earlier steps dropped")?.trim_ascii().parse().ok()
}

/// `2 digest parent="pUC19" fragment=2 parts="step 1"`, or `None` when the line is not that, which
/// makes it an [`StepKind::Unknown`] step holding the raw line
fn read_step(line: &str, number: usize) -> Option<Step> {
    let (word, rest) = next_word(line)?;
    if word.parse::<usize>().ok()? != number {
        // the number does not match the step's place, so the references cannot be trusted
        return None;
    }
    let (word, rest) = next_word(rest)?;
    let kind = StepKind::from_word(word)?;
    let mut keys: Vec<(String, String)> = Vec::new();
    let mut refs = Vec::new();
    let mut rest = rest.trim_ascii_start();
    while !rest.is_empty() {
        let eq = rest.find('=')?;
        let key = rest.get(..eq)?;
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        let (value, after) = read_value(rest.get(eq.saturating_add(1)..)?)?;
        rest = after.trim_ascii_start();
        match read_refs(&value, number) {
            Some(read) if key == PARTS && refs.is_empty() => refs = read,
            _ => keys.push((key.to_string(), value)),
        }
    }
    Some(Step { kind, keys, refs })
}

fn next_word(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_ascii_start();
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    let word = text.get(..end)?;
    if word.is_empty() { None } else { Some((word, text.get(end..).unwrap_or_default())) }
}

/// `"a value"` or `one-word`, and the rest of the line after it
fn read_value(text: &str) -> Option<(String, &str)> {
    match text.strip_prefix('"') {
        Some(quoted) => {
            let end = quoted.find('"')?;
            Some((quoted.get(..end)?.to_string(), quoted.get(end.saturating_add(1)..)?))
        }
        None => {
            let end = text.find(char::is_whitespace).unwrap_or(text.len());
            let word = text.get(..end)?;
            if word.contains('"') {
                return None;
            }
            Some((word.to_string(), text.get(end..).unwrap_or_default()))
        }
    }
}

/// `step 2, step 1` as 0-based indices, or `None` when the value is not a list of earlier steps,
/// which leaves `parts` an ordinary key
fn read_refs(value: &str, number: usize) -> Option<Vec<usize>> {
    if value.is_empty() {
        return None;
    }
    value
        .split(',')
        .map(|part| {
            let at: usize = part.trim_ascii().strip_prefix("step")?.trim_ascii().parse().ok()?;
            if at == 0 || at >= number { None } else { Some(at.saturating_sub(1)) }
        })
        .collect()
}
