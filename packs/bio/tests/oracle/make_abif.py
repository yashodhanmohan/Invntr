#!/usr/bin/env python
"""Writes the synthetic ABIF (.ab1) files into tests/corpus/sanger/synthetic.

Original work of this repository (MIT OR Apache-2.0); no real .ab1 file is used. Run from the
repo root with the oracle venv (no Biopython needed, but kept consistent with the other scripts):

    ~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/make_abif.py tests/corpus/sanger/synthetic

The output is committed, so this only needs re-running if the recipe changes. The files drive the
reader's traps and crash discipline:

- synth_acgt.ab1          FWO=ACGT (not GATC), known distinguishable channels, a negative channel
                          sample (int16 extremes), and PBAS1 != PBAS2 so reading the edited (2)
                          tag is proven.
- synth_len_mismatch.ab1  PBAS2 (10), PCON2 (8) and PLOC2 (9) disagree -> truncate to the shortest.
- synth_empty.ab1         an empty read (0 bases), channels still present.
- synth_truncated.ab1     cut in the middle of the directory array.
- synth_offset_past_end.ab1  an entry whose data offset is past the end of the file.
- synth_huge_len.ab1      an entry declaring 0x7FFFFFFF data bytes.
"""
import struct
import sys
from pathlib import Path

HEADER_LEN = 128  # data starts after the 128-byte header, as real ABIF files do
ENTRY = 28

# element type codes and sizes, matching real files (the reader keys on tag name, not these)
CHAR = (2, 1)   # PBAS, FWO
BYTE = (1, 1)   # PCON
SHORT = (4, 2)  # PLOC, DATA


def i16_be(values):
    return b"".join(struct.pack(">h", v) for v in values)


def entry_bytes(name, number, etype, esize, nelem, dsize, offset_field):
    """One 28-byte directory entry. `offset_field` is 4 raw bytes (inline data or a packed offset)."""
    assert len(name) == 4 and len(offset_field) == 4
    return (
        name
        + struct.pack(">i", number)
        + struct.pack(">h", etype)
        + struct.pack(">h", esize)
        + struct.pack(">i", nelem)
        + struct.pack(">i", dsize)
        + offset_field
        + struct.pack(">i", 0)  # data handle
    )


def build(tags, version=101):
    """tags: list of (name:bytes4, number:int, (etype,esize), nelem:int, data:bytes).

    Data of <= 4 bytes sits inline in the offset field; larger data goes in the data region after
    the header, and the directory array follows the data region.
    """
    data_region = b""
    external = []  # (offset, data)
    cursor = HEADER_LEN
    laid = []
    for name, number, (etype, esize), nelem, data in tags:
        if len(data) <= 4:
            offset_field = data + b"\x00" * (4 - len(data))
        else:
            offset_field = struct.pack(">i", cursor)
            external.append(data)
            cursor += len(data)
        laid.append((name, number, etype, esize, nelem, len(data), offset_field))
    for d in external:
        data_region += d

    dir_offset = HEADER_LEN + len(data_region)
    count = len(laid)
    directory = b"".join(entry_bytes(*e) for e in laid)

    # tdir entry (describes the directory itself), written at offset 6 in the header
    tdir = entry_bytes(b"tdir", 1, 1023, ENTRY, count, count * ENTRY, struct.pack(">i", dir_offset))
    header = b"ABIF" + struct.pack(">H", version) + tdir
    header += b"\x00" * (HEADER_LEN - len(header))
    return header + data_region + directory


def common_channels(negative=False):
    """Four distinguishable int16 channels; one holds int16 extremes when `negative`."""
    a = [100, -5, 200, 0, 32767, -32768] if negative else [100, 5, 200, 0, 300, 40]
    c = [10, 20, 30, 40, 50, 60]
    g = [11, 21, 31, 41, 51, 61]
    t = [12, 22, 32, 42, 52, 62]
    return a, c, g, t


def channel_tags(a, c, g, t):
    return [
        (b"DATA", 9, SHORT, len(a), i16_be(a)),
        (b"DATA", 10, SHORT, len(c), i16_be(c)),
        (b"DATA", 11, SHORT, len(g), i16_be(g)),
        (b"DATA", 12, SHORT, len(t), i16_be(t)),
    ]


def make_acgt():
    # FWO=ACGT, so DATA9=A, DATA10=C, DATA11=G, DATA12=T. channel_of('A') must be the first channel.
    bases2 = b"ACGTAACG"          # the edited calls (PBAS2) -- what the reader must return
    bases1 = b"TTTTTTTT"          # the original calls (PBAS1), deliberately different
    quality = bytes([2, 40, 30, 10, 20, 50, 5, 60])
    peaks = [5, 17, 29, 41, 53, 65, 77, 89]
    a, c, g, t = common_channels(negative=True)
    tags = [
        (b"PBAS", 1, CHAR, len(bases1), bases1),
        (b"PBAS", 2, CHAR, len(bases2), bases2),
        (b"PCON", 1, CHAR, len(quality), quality),
        (b"PCON", 2, CHAR, len(quality), quality),
        (b"PLOC", 1, SHORT, len(peaks), i16_be(peaks)),
        (b"PLOC", 2, SHORT, len(peaks), i16_be(peaks)),
        (b"FWO_", 1, CHAR, 4, b"ACGT"),
    ] + channel_tags(a, c, g, t)
    return build(tags)


def make_len_mismatch():
    bases = b"ACGTACGTAC"                   # 10
    quality = bytes([30, 30, 30, 30, 30, 30, 30, 30])  # 8 (the shortest)
    peaks = i16_be([1, 2, 3, 4, 5, 6, 7, 8, 9])        # 9
    a, c, g, t = common_channels()
    tags = [
        (b"PBAS", 2, CHAR, len(bases), bases),
        (b"PCON", 2, CHAR, 8, quality),
        (b"PLOC", 2, SHORT, 9, peaks),
        (b"FWO_", 1, CHAR, 4, b"GATC"),
    ] + channel_tags(a, c, g, t)
    return build(tags)


def make_empty():
    a, c, g, t = common_channels()
    tags = [
        (b"PBAS", 2, CHAR, 0, b""),
        (b"PCON", 2, CHAR, 0, b""),
        (b"PLOC", 2, SHORT, 0, b""),
        (b"FWO_", 1, CHAR, 4, b"GATC"),
    ] + channel_tags(a, c, g, t)
    return build(tags)


def corrupt_offset_past_end(valid):
    # point the first DATA entry's offset field far past the end of the file
    bytes_ = bytearray(valid)
    dir_offset = struct.unpack(">i", valid[26:30])[0]
    count = struct.unpack(">i", valid[18:22])[0]
    for i in range(count):
        off = dir_offset + i * ENTRY
        name = bytes(bytes_[off : off + 4])
        dsize = struct.unpack(">i", bytes_[off + 16 : off + 20])[0]
        if name == b"DATA" and dsize > 4:
            bytes_[off + 20 : off + 24] = struct.pack(">i", len(valid) + 10_000)
            break
    return bytes(bytes_)


def corrupt_huge_len(valid):
    bytes_ = bytearray(valid)
    dir_offset = struct.unpack(">i", valid[26:30])[0]
    count = struct.unpack(">i", valid[18:22])[0]
    for i in range(count):
        off = dir_offset + i * ENTRY
        name = bytes(bytes_[off : off + 4])
        dsize = struct.unpack(">i", bytes_[off + 16 : off + 20])[0]
        if name == b"DATA" and dsize > 4:
            bytes_[off + 16 : off + 20] = struct.pack(">i", 0x7FFFFFFF)
            break
    return bytes(bytes_)


def main():
    if len(sys.argv) != 2:
        sys.exit("usage: make_abif.py <out dir>")
    out = Path(sys.argv[1])
    out.mkdir(parents=True, exist_ok=True)

    acgt = make_acgt()
    valid_gatc = make_empty()  # a structurally valid file to corrupt into hostile shapes

    files = {
        "synth_acgt.ab1": acgt,
        "synth_len_mismatch.ab1": make_len_mismatch(),
        "synth_empty.ab1": valid_gatc,
        # cut in the middle of the directory array (keep the header, drop the tail)
        "synth_truncated.ab1": valid_gatc[: struct.unpack(">i", valid_gatc[26:30])[0] + ENTRY + 7],
        "synth_offset_past_end.ab1": corrupt_offset_past_end(acgt),
        "synth_huge_len.ab1": corrupt_huge_len(acgt),
    }
    for name, data in files.items():
        (out / name).write_bytes(data)
        print(f"  {name}: {len(data)} bytes")
    print(f"wrote {len(files)} synthetic .ab1 files to {out}")


if __name__ == "__main__":
    main()
