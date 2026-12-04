//! `Trace` methods on hand-built values: the channel law (`channel_of` via `order`, not a
//! hardcoded `GATC` map) and Biopython's `_abi_trim` (`trim`). Reading real `.ab1` files against
//! Biopython lives in `lifecraft-formats` (it can read the corpus; `bio` cannot — ruling R14).

use bench_bio::Trace;

fn trace(order: [u8; 4], channels: [Vec<i16>; 4], quality: Vec<u8>) -> Trace {
    let bases = vec![b'A'; quality.len()];
    let peaks = vec![0u32; quality.len()];
    Trace { name: "hand".into(), bases, quality, peaks, channels, order, notices: Vec::new() }
}

#[test]
fn channel_of_follows_fwo_order_not_a_gatc_map() {
    // FWO = ACGT: the first channel is A, the second C, the third G, the fourth T. A reader that
    // hardcoded DATA9=G would return the third channel for A. channel_of must use `order`.
    let t = trace(*b"ACGT", [vec![1, 1], vec![2, 2], vec![3, 3], vec![4, 4]], vec![30, 30]);
    assert_eq!(t.channel_of(b'A'), Some([1, 1].as_slice()), "A is the first channel under ACGT");
    assert_eq!(t.channel_of(b'C'), Some([2, 2].as_slice()), "C is the second channel under ACGT");
    assert_eq!(t.channel_of(b'G'), Some([3, 3].as_slice()));
    assert_eq!(t.channel_of(b'T'), Some([4, 4].as_slice()));
    // case-insensitive
    assert_eq!(t.channel_of(b'a'), Some([1, 1].as_slice()));
    // a base the instrument did not record
    assert_eq!(t.channel_of(b'N'), None);
}

#[test]
fn channel_of_on_gatc_is_the_real_file_order() {
    let t = trace(*b"GATC", [vec![9], vec![1], vec![7], vec![3]], vec![30]);
    assert_eq!(t.channel_of(b'G'), Some([9].as_slice()));
    assert_eq!(t.channel_of(b'A'), Some([1].as_slice()));
    assert_eq!(t.channel_of(b'T'), Some([7].as_slice()));
    assert_eq!(t.channel_of(b'C'), Some([3].as_slice()));
}

#[test]
fn trim_of_a_short_read_is_the_whole_read() {
    // 20 bases or fewer trim to the whole length (Biopython's `segment = 20` rule), whatever the
    // quality -- here 15 low-quality bases.
    let t = trace(*b"GATC", [vec![], vec![], vec![], vec![]], vec![2; 15]);
    assert_eq!(t.trim(0.05), 0..15);
}

#[test]
fn trim_of_an_all_low_quality_read_is_empty() {
    // Every base scores below the cutoff, so the cumulative sum never rises above 0 and the region
    // is empty -- a verdict ("too poor to use"), not an error. Needs more than 20 bases to pass
    // the short-read rule.
    let t = trace(*b"GATC", [vec![], vec![], vec![], vec![]], vec![2; 40]);
    assert_eq!(t.trim(0.05), 0..0);
}

#[test]
fn trim_keeps_a_high_quality_middle() {
    // Low-quality ends, a high-quality middle: the region starts inside the good run and ends at
    // the last base before the quality collapses. 30 bases, so past the short-read rule.
    let mut q = vec![2u8; 5];
    q.extend(std::iter::repeat_n(40, 20));
    q.extend(std::iter::repeat_n(2, 5));
    let t = trace(*b"GATC", [vec![], vec![], vec![], vec![]], q);
    let r = t.trim(0.05);
    assert!(r.start >= 1 && r.start <= 5, "start {} should be in the low-quality lead", r.start);
    assert!(r.end >= 24 && r.end <= 25, "end {} should be at the tail of the good run", r.end);
    assert!(r.start < r.end);
}
