//! A Sanger read: the base calls, their quality and peak positions, and the four processed
//! chromatogram channels. This is an **algorithm input, not a document** (§3.1): a `Record` saves
//! as GenBank, which has nowhere to put per-base quality or four 14,000-point channels, so a read
//! kept as a `Record` would lose all of that on the next Save. `Trace` is produced by
//! `bench_formats::read_trace`.
//!
//! Coordinates are 0-based. `bases`, `quality` and `peaks` are the same length (the reader cuts
//! them to the shortest if the file disagrees). The channels are independent and keep their own
//! length. The base each channel carries comes from the file's `FWO_1` tag (`order`), never a
//! hardcoded map: the channel order is `GATC` on common instruments but `ACGT` on others.

use core::ops::Range;

/// A Sanger read from an ABIF `.ab1` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trace {
    /// The read's name (the file name).
    pub name: String,
    /// The called bases (ABIF `PBAS2`, the edited calls).
    pub bases: Vec<u8>,
    /// Per-base Phred quality (`PCON2`), same length as `bases`.
    pub quality: Vec<u8>,
    /// Per-base peak location into the channels (`PLOC2`), same length as `bases`.
    pub peaks: Vec<u32>,
    /// The four processed channels (`DATA9`..`DATA12`), signed `int16`, in the file's channel order.
    pub channels: [Vec<i16>; 4],
    /// The base each channel carries (`FWO_1`, 5′→3′ of the file), e.g. `*b"GATC"`.
    pub order: [u8; 4],
    /// Things the reader noticed (a length disagreement that was truncated). The caller surfaces
    /// these; `read_trace` cannot pad a short field without inventing data (§3.2).
    pub notices: Vec<String>,
}

impl Trace {
    /// The channel for a base (`A`/`C`/`G`/`T`, case-insensitive), found through `order` — not a
    /// hardcoded `DATA9 = G` map, which is wrong on an `ACGT` instrument.
    pub fn channel_of(&self, base: u8) -> Option<&[i16]> {
        let want = base.to_ascii_uppercase();
        let i = self.order.iter().position(|&b| b.to_ascii_uppercase() == want)?;
        self.channels.get(i).map(Vec::as_slice)
    }

    /// Biopython's `_abi_trim` good region (`abi-trim`), **not** textbook Mott — the two disagree
    /// on real reads by over 100 bases because Biopython does not reset the start after a quality
    /// dip. Step for step:
    ///
    /// 1. A read of 20 bases or fewer trims to its whole length.
    /// 2. With `pₙ = 10^(−qₙ/10)`, walk a cumulative sum of `(cutoff − pₙ)` seeded at 0 (the first
    ///    base never contributes, matching Biopython), clamped up to 0 whenever it would go
    ///    negative.
    /// 3. `trim_start` is the first index where the clamped sum is set non-negative and is never
    ///    reset; `trim_finish` is the first index of the maximum. The region is
    ///    `trim_start..trim_finish` (finish exclusive). A read that never rises trims to empty.
    pub fn trim(&self, cutoff: f64) -> Range<usize> {
        let n = self.quality.len();
        if n <= 20 {
            return 0..n;
        }
        let mut running = 0.0f64; // the clamped cumulative sum; seeded at 0 for the first base
        let mut best = 0.0f64; // the maximum running value so far (cummul[0] = 0)
        let mut trim_start = 0usize;
        let mut trim_finish = 0usize; // first index of the maximum
        let mut started = false;
        for (i, &q) in self.quality.iter().enumerate().skip(1) {
            // Biopython adds `cutoff - p` to the running sum; keep that order, float addition is not
            // associative and a near-tie at the maximum could move `trim_finish`.
            let base_score = cutoff - 10f64.powf(-f64::from(q) / 10.0);
            let score = running + base_score;
            if score < 0.0 {
                running = 0.0;
            } else {
                running = score;
                if !started {
                    trim_start = i;
                    started = true;
                }
            }
            if running > best {
                best = running;
                trim_finish = i;
            }
        }
        trim_start..trim_finish
    }
}
