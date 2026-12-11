# `orf_codon`: open reading frames

The instrument looks for open reading frames on both strands of a DNA or RNA sequence (U is read
as T):
- An ORF runs from an ATG to the first in-frame stop (TAA, TAG or TGA), standard genetic code.
- It must have at least `min_aa_len` residues, the start M counted and the stop not.
- After an ORF, the search in that frame goes on after its stop. So an ATG inside an ORF, in the
  same frame, starts no ORF of its own.
- An ATG with no stop before the end of the sequence is not counted.

For the longest ORF (the first found on a tie: the plus strand's frames 1, 2, 3, then the minus
strand's) it gives:
- the protein;
- the codon counts;
- GC3: the share of codons whose third base is G or C, over all its codons, **start and stop
  included**. This is not GC3s, which counts synonymous sites only.

GC% is over the whole sequence. Ambiguous letters count in the length but are neither G nor C.

## Coordinates

Both strands use 1-based coordinates on the forward strand. A minus-strand ORF's `start_nt` is the
forward position of the first base of its start codon, the higher number. Its `end_nt` is the
forward position of the last base of its stop codon, the lower one. The `frame` of a minus-strand
ORF (1 to 3) counts from the start of the reverse complement.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **RNA works.** 0.1.2 looked for the text "ATG", so an RNA sequence (AUG) had no ORF at all
  (known answer 2).
- **Minus-strand coordinates are forward-strand coordinates.** 0.1.2 gave them on the reverse
  complement without saying so (known answer 3).
- **GC3 is null when there is no ORF.** 0.1.2 gave 0.
- **Refused, where 0.1.2 gave a number:**
  - a letter that is not a nucleotide or IUPAC ambiguity code (0.1.2 read a protein sequence as
    DNA and found 0 ORFs);
  - `min_aa_len` below 1 or not a whole number (0.1.2 silently used 10 for −3).
- **Ambiguity letters** (N, R, Y, ...) are accepted, never form part of a start or a stop, and
  translate as X. `ambiguous_bases` counts them.
- `codon_usage` and `orfs` are now declared outputs. The `orfs` list stops at the 20 longest;
  `orf_count` counts all.

## What a second witness should check

1. **A real gene.** No known answer is a published sequence. A witness should take a GenBank
   record with an annotated CDS and check that its CDS is among the ORFs with the right
   coordinates and protein.
2. **Alternative starts and codes.** Only ATG starts an ORF, and only the standard code is used.
   Bacterial GTG/TTG starts, mitochondrial codes and selenocysteine are not modelled.
3. **Circular sequences.** An ORF that wraps around the end of a plasmid is not found.
4. **Ties and nesting.** On a tie, the reported longest ORF depends on the search order stated
   above. ORFs in different frames may overlap; all are listed.
5. **An ambiguous stop.** A codon such as TAR (TAA or TAG, both stops) is read as X and does not
   end the ORF. A witness may prefer to end it there.

## Known answers (6 cases)

All were fixed before the new code ran, by hand. They were also checked by a separate six-frame
scanner written for this purpose. On the 0.1.2 binary:
- case 2 found no ORF;
- case 3 gave reverse-strand coordinates;
- case 4 gave GC3 0 instead of null;
- case 6 failed only on the new `ambiguous_bases` reading.

1. ATG + 9 × GCC + TAA: 1 ORF, MAAAAAAAAA. Two checks added: GC3 $= 10/11$ (third bases G, nine C,
   A), and 9 GCC codons (kept from 0.1.2).
2. The same written with U: the same ORF.
3. Its reverse complement: the ORF on the minus strand, `start_nt` 33, `end_nt` 1.
4. ATG then ten AAA: no stop anywhere and no ATG on the minus strand, so no ORF and a null GC3.
5. ATG ATG AAA TAA: one ORF, MMK. GC $= 2/12$; GC3 $= 2/4$.
6. ATG NNN GCC TAA: MXA, 3 ambiguous bases.

## Sources

The standard genetic code (NCBI translation table 1). No code was read from ORFfinder, EMBOSS
getorf, Biopython or any other implementation.
