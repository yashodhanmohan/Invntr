# Oracle: Biopython's answers about the test corpus

`dump.py` runs Biopython over every file in `tests/corpus/` and freezes the answers as JSON in
`tests/oracle/expected/`. The JSON is committed. Rust tests compare LifeCraft's answers to it.
Biopython is only an oracle we run; no Biopython code is copied into Rust.

## Regenerate

```bash
# once: the venv lives outside the repo
python3 -m venv ~/.venvs/lifecraft-oracle
~/.venvs/lifecraft-oracle/bin/pip install -r tests/oracle/requirements.txt

# corpus (NCBI, one request per 0.6 s; skips files that exist) and the hand-made files
bash tests/oracle/fetch_corpus.sh
~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/make_handmade.py tests/corpus

# the answers (always python -I)
~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/dump.py tests/corpus tests/oracle/expected

# nearest-neighbour Tm (276 entries: default PCR conditions, plus low Na+ and dNTPs >= Mg2+)
~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/dump_tm.py tests/oracle/expected/tm.json

# restriction digests (20 enzymes on every corpus record)
~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/dump_digest.py tests/corpus tests/oracle/expected/digest.json

# user-defined enzymes: where two custom enzymes cut (I-SceI and a lab's own site)
~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/dump_custom.py tests/oracle/expected/custom_enzymes.json

# which LOCUS line shapes Biopython reads
~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/dump_locus.py tests/oracle/expected/locus.json

# Sanger read alignment: optimal fitting-alignment scores (self-checks its aligner config first)
~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/dump_align.py tests/oracle/expected/align.json
```

`bash tests/oracle/fetch_corpus.sh --local` puts the 4.6 Mb E. coli K-12 genome (`NC_000913`) in
`tests/corpus-local/`, which is gitignored. It is for performance tests only and has no JSON.

Downloaded files are untrusted data: they are only read as text, never executed.

Pinned: Biopython 1.88 (`requirements.txt`). `dump.py` prints the version it ran with.

## File names

One JSON per record: `expected/<stem>.json` for a one-record file (`L09137.gb` gives
`L09137.json`), and `expected/<stem>.<n>.json` for a file with several records, `n` counting
from 0 (`multi.0.json` is pUC19, `multi.1.json` is pBR322). Corpus stems are unique.

## Fields

All coordinates are 0-based, half-open `[start, end)`. Strand is `1`, `-1` or `0` (none).

| field | meaning |
|---|---|
| `name` | LOCUS name (GenBank) or the first word of the FASTA header |
| `topology` | `circular` or `linear`. FASTA records are `linear` |
| `length` | bases |
| `seq_sha256` | SHA-256 (hex) of the sequence as ASCII, **upper-cased** |
| `features[]` | in file order; see below |
| `translations` | `{"<feature index>": "PROTEIN"}` for every `CDS`; includes the final `*` |
| `six_frame` | six strings: frames 0, 1, 2 of the forward strand, then frames 0, 1, 2 of the reverse complement |
| `orfs_75` | `[[start, end, strand], ...]`, ORF rule below, minimum 75 aa |
| `sites` | `{"EcoRI": [cut, ...], ...}`: 0-based gap index of the top-strand cut, sorted |
| `unverified` | enzyme names Biopython does not have (`sites` leaves them out). Empty today |

A feature is `{"type", "location": [[start,end,strand],...], "operator": "join"|"order"|null,
"partial_start", "partial_end", "qualifiers": [[key, value|null],...]}`.

- `location` lists the parts in Biopython's `.parts` order, which is 5'-to-3' order of the
  feature. For `join(a,b)` that is file order; for `complement(join(a,b))` or `complement(order(a,b))` it is **reversed**
  (`complement(join(5188..5243,1..16))` gives `[[0,16,-1],[5187,5243,-1]]`).
- `operator` is `null` for a single range.
- `partial_start` is true when the lowest coordinate of the whole location is written `<`;
  `partial_end` when the highest is written `>`. This is about the genomic left and right end,
  not the strand (`complement(<23231)` has `partial_start` true).
- `qualifiers` is every `(key, value)` pair as Biopython returns it: grouped by key (the
  interleaving of different keys in the file is lost), repeated keys give repeated pairs.
  A qualifier without a value (such as `/pseudo`) comes back from Biopython as `""`, and
  that is what the JSON holds, not `null`. A wrapped `/note` comes back with the line breaks replaced by single spaces; a wrapped
  `/translation` with no spaces at all. `dump.py` asserts the corpus has at least one wrapped
  `/note` and one wrapped `/translation`, so both behaviours are pinned.

### Translation details

- A `CDS` is extracted (join, complement, in 5'-to-3' order), `codon_start - 1` bases are
  dropped, a trailing partial codon is dropped, then translated with
  `translate(table=<transl_table or 1>, cds=False)`. `cds=False` means a non-ATG start codon
  is **not** turned into `M`: a CDS starting `GTG` or `TTG` gives `V` or `L` here while its
  `/translation` qualifier says `M`. (Lambda has 10 such CDSs, pBR322 one.)
- Ambiguous codons: Biopython gives the amino acid when every expansion of the codon codes for
  the same one (`CGN` is `R`), otherwise `X`. `AF398636` has one `n`: five of the six frames give `X` at it, and
  reverse-complement frame 1 gives `R` (`CGN`).
- Six-frame strings drop a trailing partial codon.

### Sites

`RestrictionBatch(names).search(seq, linear=<topology == linear>)`. Biopython returns the
1-based position of the first base after the cut; `dump.py` subtracts 1. On circular records
cuts are taken modulo the length, so a cut after the last base is `0`. Matching is on the
upper-cased sequence. The enzyme list is the first column of `crates/bio/data/enzymes.tsv`, which
`make_enzymes.py` writes from Biopython's `Bio.Restriction` data (see `ATTRIBUTION.md`):

```bash
~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/make_enzymes.py crates/bio/data/enzymes.tsv
```

Regenerate the TSV first, then the answers. `expected/enzymes.json` is not a record. It holds
`enzyme_defs` (`{name: {site, top, bottom, elucidate}}`: Biopython's recognition site and the two
cut positions counted from the 5' end of the site, checked against `elucidate()` at dump time) and
`probes` (one tiny sequence per enzyme and orientation, with Biopython's cuts for it as linear and,
rotated and padded to 60 bases or more as `circ_seq`, as circular).

`expected/genetic_codes.json` is not a record either. It holds every NCBI genetic code Biopython
knows (`Bio.Data.CodonTable.unambiguous_dna_by_id`), keyed by table number: `amino_acids` (the
64 codons in T, C, A, G order; a stop codon with no amino acid is `*`), `stops` and `starts`.
`crates/bio/src/genetic_code.rs` holds the same facts and is checked against it.

## ORF rule

`dump.py` implements this rule; Task 5 implements the same rule byte for byte.

> Start codon `ATG` only. A stop (`TAA`, `TAG`, `TGA`) is required, so an open end at the end
> of a linear sequence is not an ORF. For each stop codon, report only the longest ORF, from the
> most upstream in-frame `ATG` with no stop between it and that stop; nested ATGs are not
> reported separately. `end` includes the stop codon. The length in aa excludes the stop and
> must be at least 75. Both strands. On circular records an ORF may wrap the origin, but may
> not be longer than the sequence. Output is sorted by (start, strand).

How the oracle reads the rule where it is silent:

- Coordinates are always on the top strand. A minus-strand ORF is found on the reverse
  complement and mapped back: `start = n - (s' + len)`, `end = start + len`.
- A wrapping ORF has `start > end`: `end` is `start + len - n`. (`[900,145,1]` in a 1001 bp
  record.) A non-wrapping ORF that ends exactly at the last base has `end = n`, not 0.
- On a circle the reading frame is not tied to the origin: an ATG at any position `s` reads
  `s, s+3, ...` modulo `n`, and the ORF (stop included) must fit in `n` bases. When several
  ATGs reach the same stop, the longest wins.
- Sort key is the plain numeric pair `(start, strand)`, so `-1` sorts before `1`.
- Upper/lower case does not matter; any base that is not `A`, `C`, `G`, `T` matches no codon.

For linear records `dump.py` checks its answer against a second, frame-by-frame implementation
and fails if they differ.

## pcr.json

The cases are hand-written in `tests/oracle/pcr_cases.json` (template file, primer names, both
oligos 5'→3' with any tail, `min3`). `dump.py` copies each case's inputs into `pcr.json` and adds
`products`: `[{"seq", "template_start", "template_end", "wraps", "fwd_tail", "rev_tail"}, ...]`,
sorted by `template_start`, then length. `seq` is upper case; `template_start..template_end` is
the amplified part of the template (0-based, half-open, top strand, tails not included);
`wraps` when it runs across the origin (then `template_end <= template_start`).

Rule (the same text is in `crates/bio/src/pcr.rs`):

- A primer binds where its 3'-most `k` bases (`min3` clamped to 10..30, then to its length) match
  the template exactly (A/C/G/T, case ignored), on either strand and across the origin of a
  circle. The annealing part grows toward the primer's 5' end while bases keep matching, never
  longer than the template; what is left 5' of it is the tail.
- `s` = forward annealing start (forward primer on `+`), `e` = reverse annealing end (reverse
  primer on `−`), unwrapped. `L = e − s` on a linear template, `((e − s − 1) mod n) + 1` on a
  circle. A pair gives a product when `L` is at least both annealing lengths. On a circle,
  primers that face apart amplify the rest of the circle (inverse PCR); on a line they give none.
- Product = forward tail + template `[s, s+L)` (wrapped by concatenation) + reverse complement of
  the reverse tail, built with Biopython `Seq` slicing and `reverse_complement`. `dump.py` also
  asserts every product starts with the forward oligo and ends with the reverse complement of
  the reverse oligo.

## clone.json

The cases are hand-written in `tests/oracle/clone_cases.json` (the inputs, the parts and the
overlaps); `dump.py` computes each product by explicit slicing and writes it to `clone.json`.
A corpus case names a file; a designed case writes its bases out, because no public plasmid holds
the Golden Gate parts the spec asks for.

A **part** is a window of its input's top strand: `start` is 0-based, `len` is the footprint
length (the single-stranded bases of both ends included) and may run across the origin of a circle,
`reversed` says the part is used turned round, and `overhang` is how many bases the join before it
drops from its front. `close` is how many the join that closes a circle drops from the back of the
last part. So the product is

```
parts[0] + parts[1][o1:] + ... + parts[k][ok:]        minus the last `close` bases
```

Per case, `clone.json` holds `name`, `kind` (`ligate`, `gibson`, `goldengate` or `error`),
`comment`, and then either `pieces` (every part's footprint as it is used, upper case) with
`product` and `circular`, or, for an `error` case, the `method` that must refuse it, the `expect`ed
`BioError` variant and the `bases` it must name. `flip_pieces` lists the pieces the Rust test hands
over turned round, which must not change the product.

`dump.py` checks three things while it builds the products, so a wrong hand-written window fails
here rather than in Rust:

- for a case that names enzymes, every part boundary is a cut Biopython finds. Biopython reports
  the 1-based base after the top-strand cut, so `cut = position - 1`, and the other strand is cut
  at `cut - ovhg` (its `ovhg` has the opposite sign to LifeCraft's `bottom - top`);
- for a Golden Gate case, no kept part holds the enzyme's recognition sequence on either strand and
  every piece left over does;
- for a Gibson case, the overlap of each pair is the longest exact match between the end of one
  piece and the start of the next, equals the case's `overhang`, and occurs exactly twice across
  the whole input.

A Gibson case also asserts its product is a rotation of the record named in `rotation_of`.

## messy.gb

Biopython cannot read `messy.gb` as written (tabs inside the sequence block, no final `//`).
`dump.py` parses an in-memory cleaned copy (CRLF to LF, tabs to spaces, trailing whitespace
stripped, `//` appended) and asserts that the result is byte-identical to the answers for
`L09137.gb`. So `messy.json` equals `L09137.json`: LifeCraft must reach pUC19's model from the
messy bytes.

## SnapGene `.dna` files

Real SnapGene files are never committed. `tests/oracle/fetch_local_dna.sh` copies Biopython's
`Tests/SnapGene/*.dna` into `tests/corpus-local/snapgene/` (gitignored; the clone it makes lives in a
temporary folder and is deleted). Then:

```bash
~/.venvs/lifecraft-oracle/bin/python -I tests/oracle/dump.py --snapgene tests/corpus-local/snapgene tests/corpus-local/expected
```

writes `tests/corpus-local/expected/<stem>.json` (also gitignored). The fields are those above
(`topology`, `length`, `seq_sha256`, `features`), plus `primer_count` (the `primer_bind` features
Biopython found) and `bio_name`. `name` is the file name without extension, because that is how
LifeCraft names the record; Biopython's own name is often `<unknown name>`.

`cargo test -p lifecraft-formats --test snapgene` compares every local file with its JSON. With no
local folder it prints `skipped: no local .dna corpus` and passes. The synthetic `tests/corpus/synthetic_*.dna`
(built by `make_handmade.py`) always run.

## digest.json

`dump_digest.py` writes one entry per (corpus record, enzyme) for 20 enzymes covering blunt, 5′
overhang, 3′ overhang and Type IIS cutters: `file`, `record` (index in the file), `enzyme`,
`topology`, `length`, `cuts` (how many places the enzyme cuts), `rotation` (see below), `ovhg`
(Biopython's signed overhang), `elucidate` (its cut notation) and `fragments`, a list of
`{"len": n}` for the pieces of `catalyse`.

- The lengths are **top-strand** pieces and sum to the record's length. LifeCraft compares them
  with `Fragment::top_strand().len()`; a `Fragment::footprint` counts a sticky end's bases on both
  of the pieces that share it, so footprints sum to more.
- `ovhg` has the **opposite sign** to LifeCraft's `bottom − top`: EcoRI's 4-base 5′ overhang is
  `-4` here and `+4` in LifeCraft.
- On a circular sequence Biopython's `catalyse` mis-orders its cuts when a recognition site
  straddles the origin: pUC19 with BsmBI gives pieces of 2728 and 0 bases for a 2686 bp plasmid.
  Fragment lengths do not depend on where the origin is, so the oracle rotates the sequence until
  `catalyse` is self-consistent (the pieces sum to the length and there is one per cut) and records
  the rotation it used. Only pUC19/BsmBI (a site across the origin) and SV40/HaeIII need one.
- `messy.gb` is skipped: Biopython cannot read it as written, and its content is `L09137.gb`'s.

## locus.json

`dump_locus.py` writes 104 LOCUS lines in the column layout LifeCraft's GenBank writer uses and records
what Biopython makes of each (`{"biopython", "entries": [...], "comments": [...]}`). The candidates
are every combination of thirteen names, no molecule type or `DNA`, `linear` or `circular`, and the line
ending right after the topology (`trimmed`) or padded with spaces to column 79 (`padded`). The names:
`AF234296.1` (8958 bp), `synthetic_valid` (240 bp), a 20-character and a 30-character name (8958 bp),
`pUC19_Δins_v2` (13 characters in 14 bytes, 8958 bp), a 20- and a 21-character name at 1 000 000 bp,
the three shortened LOCUS names LifeCraft writes for its long product names (23 characters,
8958 bp), and the LOCUS words it writes for names that fit but are not one word of printable ASCII
(`SYNPUC19CV_PCR_F1-R1` for `SYNPUC19CV PCR F1-R1`, `pUC19__ins_v2` for `pUC19_Δins_v2`, `pUC_` for
`pUC🧬`). Each entry holds the inputs, the exact `line`, and Biopython's `error`, `name`, `length`,
`topology`, `molecule_type` and `warnings`. `accepted` is true when there is no error and no
warning and the name, length and topology are those written.

What Biopython 1.88 does:

- A trimmed line that ends at `circular` is refused: "LOCUS line does not contain space at
  position 64". Biopython checks the character after the topology column, and on a trimmed line
  that is the newline. The molecule type does not matter.
- A trimmed line that ends at `linear` is read, with a "Truncated LOCUS line" warning.
- A line padded to column 79 is read without a warning, with or without a molecule type.
- Columns are characters, not bytes: `pUC19_Δins_v2` padded by characters is read cleanly.
- A name too long for columns 13-40 together with the length (30 characters at 8958 bp, 21 at
  1 000 000 bp) shifts the rest of the line: Biopython reads the name and length only ("Malformed
  LOCUS line"), and the topology and molecule type are lost. Padding does not help.

`comments` holds six records whose LOCUS name is not the record's name (cut, or made one ASCII word) and the full name in a COMMENT block, as
LifeCraft writes it (`LifeCraft name "<name>"`; `\` and `"` escaped with a backslash, anything that
is not printable ASCII written `\u{hex}`, at most 67 characters per line after the indent, never
split inside an escape, a space at either end of a line written `\u{20}`). Each entry: `locus_name`,
`full_name`, `comment_lines`, `ascii` (the whole record is plain ASCII, so a reader that decodes it
as cp1252, as Biopython does on Windows, sees the same columns), and Biopython's `error`,
`warnings`, `topology` and `comment`. Biopython reads all six cleanly; it joins the lines of a
COMMENT with newlines.

`crates/formats/tests/locus_oracle.rs` checks that the writer's line for FASTA and `.dna` records
of both topologies is one of the accepted entries, and that a name the LOCUS line cannot hold as it
is (too long, spaces, anything outside printable ASCII) gets a LOCUS word that is an accepted entry
and a COMMENT block that is an accepted one, and reads back in LifeCraft as the same name.
