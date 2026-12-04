//! ABIF `.ab1` Sanger trace files, read only.
//!
//! ABIF is a tag-based binary format (TIFF-like). After a 4-byte `ABIF` magic and a 2-byte
//! version, a **directory entry at file offset 6** describes the directory itself: its element
//! count and the offset of the directory array. Each directory entry is 28 bytes —
//! `name` (4 bytes), `number` (i32), `elementtype` (i16), `elementsize` (i16), `numelements`
//! (i32), `datasize` (i32), `dataoffset` (i32), `datahandle` (i32) — all big-endian. Data of
//! `datasize ≤ 4` sits **in the `dataoffset` field itself** (the 4 bytes at entry offset + 20);
//! larger data is at `dataoffset`. A tag is identified by `(name, number)`.
//!
//! Tags read (the `2` tags are the **edited** calls, matching Biopython's `r.seq`; `PBAS1` is the
//! original):
//!
//! | tag | element | what |
//! |---|---|---|
//! | `PBAS2` | char | the called bases |
//! | `PCON2` | byte | per-base Phred quality |
//! | `PLOC2` | short | per-base peak location |
//! | `FWO_1` | char | the base each of `DATA9..12` is, 5′→3′ (the channel order) |
//! | `DATA9`–`DATA12` | short (**signed** `int16`) | the four processed channels |
//!
//! The channel-to-base map comes from `FWO_1`, never hardcoded. `DATA` is **signed** `int16`: a
//! baseline-subtracted sample can be negative, and a `u16` read would wrap it to ~65000.
//!
//! Crash discipline (the SnapGene reader's, §3.8): every offset and length is checked against the
//! file size before any read; nothing is allocated from a length field (data is sliced from the
//! bytes that are actually there); caps bound the directory, the points per channel and the bases.

use bench_bio::Trace;

use crate::{FormatError, Result};

/// The 4-byte ABIF magic at offset 0.
pub const ABIF_MAGIC: &[u8; 4] = b"ABIF";

/// The directory entry that describes the directory sits here (after `ABIF` + the 2-byte version).
const DIR_ENTRY_OFFSET: usize = 6;
/// Bytes in one directory entry.
const ENTRY_LEN: usize = 28;
/// The `dataoffset` field is 20 bytes into an entry; `datasize ≤ 4` data is stored there inline.
const INLINE_AT: usize = 20;
/// Most directory entries read (a hostile count cannot make us walk forever).
const MAX_TAGS: usize = 200_000;
/// Most points in one channel.
const MAX_POINTS: usize = 64 * 1024 * 1024;
/// Most bases in a read.
const MAX_BASES: usize = 64 * 1024 * 1024;

struct Entry {
    name: [u8; 4],
    number: i32,
    datasize: i32,
    dataoffset: i32,
    /// Where this entry sits in the file, for resolving `datasize ≤ 4` inline data.
    at: usize,
}

fn be_i32(s: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_be_bytes(s.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn entry_at(bytes: &[u8], at: usize) -> Option<Entry> {
    let s = bytes.get(at..at.checked_add(ENTRY_LEN)?)?;
    Some(Entry { name: s.get(0..4)?.try_into().ok()?, number: be_i32(s, 4)?, datasize: be_i32(s, 16)?, dataoffset: be_i32(s, 20)?, at })
}

/// The bytes of an entry's data, checked against the file; `None` if the offset or length runs off
/// the end. Nothing is allocated — the slice points into `bytes`.
fn entry_data<'a>(bytes: &'a [u8], e: &Entry) -> Option<&'a [u8]> {
    let size = usize::try_from(e.datasize).ok()?;
    if e.datasize <= 4 {
        // inline: the data sits in the dataoffset field itself
        let start = e.at.checked_add(INLINE_AT)?;
        bytes.get(start..start.checked_add(size)?)
    } else {
        let start = usize::try_from(e.dataoffset).ok()?;
        bytes.get(start..start.checked_add(size)?)
    }
}

/// The tags read, as `(name, number, label)`.
const TAGS: [(&[u8; 4], i32, &str); 8] = [
    (b"PBAS", 2, "PBAS2"),
    (b"PCON", 2, "PCON2"),
    (b"PLOC", 2, "PLOC2"),
    (b"FWO_", 1, "FWO_1"),
    (b"DATA", 9, "DATA9"),
    (b"DATA", 10, "DATA10"),
    (b"DATA", 11, "DATA11"),
    (b"DATA", 12, "DATA12"),
];
const PBAS: usize = 0;
const PCON: usize = 1;
const PLOC: usize = 2;
const FWO: usize = 3;
const DATA9: usize = 4;

fn bad(tag: &str) -> FormatError {
    FormatError::AbifBadTag { tag: tag.to_string() }
}

fn label(k: usize) -> &'static str {
    TAGS.get(k).map_or("?", |t| t.2)
}

/// Big-endian `int16` points. An odd length or more than `MAX_POINTS` points is a bad tag, checked
/// before anything is decoded.
fn shorts(d: &[u8], tag: &str) -> Result<Vec<i16>> {
    if !d.len().is_multiple_of(2) || d.len() / 2 > MAX_POINTS {
        return Err(bad(tag));
    }
    Ok(d.as_chunks::<2>().0.iter().map(|&c| i16::from_be_bytes(c)).collect())
}

/// Read a Sanger trace from ABIF `.ab1` bytes. `name` becomes the trace's name.
pub fn read_trace(bytes: &[u8], name: &str) -> Result<Trace> {
    if bytes.get(0..4) != Some(ABIF_MAGIC.as_slice()) {
        return Err(FormatError::NotAbif);
    }
    // The directory entry at offset 6 describes the directory array: its `numelements` is the
    // entry count (field at entry offset + 12) and its `dataoffset` is where the array starts.
    let tdir = entry_at(bytes, DIR_ENTRY_OFFSET).ok_or(FormatError::AbifTruncated)?;
    let count = usize::try_from(be_i32(bytes, DIR_ENTRY_OFFSET + 12).ok_or(FormatError::AbifTruncated)?).map_err(|_| FormatError::AbifTruncated)?;
    let dir_off = usize::try_from(tdir.dataoffset).map_err(|_| FormatError::AbifTruncated)?;

    // Only a slice per tag is kept while walking (a later duplicate replaces an earlier one, as in
    // Biopython's dict); copying and decoding happen once, after the walk, so a file of thousands
    // of duplicate entries over one large region costs no more than one entry.
    let mut found: [Option<&[u8]>; TAGS.len()] = [None; TAGS.len()];
    for i in 0..count.min(MAX_TAGS) {
        let off = dir_off.checked_add(i.checked_mul(ENTRY_LEN).ok_or(FormatError::AbifTruncated)?).ok_or(FormatError::AbifTruncated)?;
        let e = entry_at(bytes, off).ok_or(FormatError::AbifTruncated)?;
        let Some(k) = TAGS.iter().position(|&(n, num, _)| &e.name == n && e.number == num) else { continue };
        let raw = entry_data(bytes, &e).ok_or_else(|| bad(label(k)))?;
        if let Some(slot) = found.get_mut(k) {
            *slot = Some(raw);
        }
    }
    let tag = |k: usize| found.get(k).copied().flatten().ok_or_else(|| bad(label(k)));

    let pbas = tag(PBAS)?;
    if pbas.len() > MAX_BASES {
        return Err(bad("PBAS2"));
    }
    let mut bases = pbas.to_vec();
    let pcon = tag(PCON)?;
    if pcon.len() > MAX_BASES {
        return Err(bad("PCON2"));
    }
    let mut quality = pcon.to_vec();
    // A peak is a position in the channels; a negative one is not a position, and turning it into
    // 0 would invent data, so it is a bad tag.
    let mut peaks = shorts(tag(PLOC)?, "PLOC2")?.into_iter().map(|v| u32::try_from(v).map_err(|_| bad("PLOC2"))).collect::<Result<Vec<u32>>>()?;
    let order: [u8; 4] = tag(FWO)?.try_into().map_err(|_| bad("FWO_1"))?;
    let channels: [Vec<i16>; 4] =
        [shorts(tag(DATA9)?, "DATA9")?, shorts(tag(DATA9 + 1)?, "DATA10")?, shorts(tag(DATA9 + 2)?, "DATA11")?, shorts(tag(DATA9 + 3)?, "DATA12")?];

    // Lengths must agree; if they do not, cut all three to the shortest and say so. Never pad —
    // an invented quality or peak is fabricated data (§3.2). The channels keep their own length.
    let mut notices = Vec::new();
    let min = bases.len().min(quality.len()).min(peaks.len());
    if bases.len() != min || quality.len() != min || peaks.len() != min {
        notices.push(format!(
            "this read's bases ({}), quality ({}) and peak positions ({}) are not the same length; all three were cut to the shortest, {min}",
            bases.len(),
            quality.len(),
            peaks.len()
        ));
        bases.truncate(min);
        quality.truncate(min);
        peaks.truncate(min);
    }

    Ok(Trace { name: name.to_string(), bases, quality, peaks, channels, order, notices })
}
