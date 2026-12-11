# life: notes

## What makes this instrument thin

`life` runs many kinds of operation through one instrument: reading and writing sequence files,
finding restriction sites, digests, three kinds of cloning, primer melting temperature, primer
checks and design, mutagenesis primers, translation, and Sanger read verification. It has two
known answers:

1. EcoRI sites in a 21-base sequence (sites at 4 and 13, cut after base 4).
2. One primer's melting temperature, compared with what Biopython 1.88 gives for the same primer.
   That is a comparison with another program, not with a published value.

So about two of its twelve kinds of operation are checked, each on one easy input. Every other
result it gives has no known answer behind it. Until that changes, check its results another way
before you rely on them. The manifest's summary says the same, so the registry shows it.

The other thin instruments were hardened on 11 December 2026 (issue #15). This one was not: its
known answers are still to be written.

## What a second witness should check

This list was drafted from the manifest and the command list. The instrument was not probed for it.

1. **Restriction sites.** The one case is a palindromic six-base cutter on a short linear sequence.
   Not seen: a site that spans the origin of a circular sequence, an enzyme that cuts outside its
   site, a degenerate site, a non-palindromic site on the reverse strand, overlapping sites.
2. **Primer melting temperature.** Work one by hand from the published nearest-neighbour
   parameters (SantaLucia, PNAS 95 (1998) 1460), showing the sum, and try other salt, magnesium and
   dNTP conditions.
3. **Digests, gel lanes, cloning, PCR products, primer design, mutagenesis.** No known answer
   checks any assembled sequence, fragment length or junction. Short sequences written by hand,
   where the product is unambiguous, would do it.
4. **Translation and reading frames.** The genetic-code table, all six frames, the reverse strand,
   how a stop is handled.
5. **Files.** GenBank, FASTA and other formats read and written back: feature coordinates,
   features that cross the origin of a circular sequence.
6. **Sanger verification.** Read alignment and its verdicts, on the public reads under
   `packs/bio/tests/corpus/sanger/`.

## The enzyme table

The restriction enzyme table compiled into this instrument holds facts read from Biopython 1.88,
which compiled them from REBASE. Whether it can ship under MIT OR Apache-2.0 is not confirmed
yet; `ATTRIBUTION.md` has the details.
