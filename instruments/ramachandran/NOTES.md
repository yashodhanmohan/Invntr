# `ramachandran`: backbone dihedral angles

The instrument reads the N, CA and C atoms of one model of a PDB or mmCIF file. For each residue
that has a bonded neighbour on both sides, it computes $\phi$ (C$_{i-1}$-N-CA-C), $\psi$
(N-CA-C-N$_{i+1}$) and $\omega$ (CA$_{i-1}$-C$_{i-1}$-N-CA). It then sorts the residue into coarse
rectangular $\phi/\psi$ boxes.

## What it is not

- **It is not MolProbity.** The boxes (helix, sheet, left-handed helix; favored, allowed, outlier)
  were written for this instrument and come from no reference. MolProbity uses contours drawn
  from high-quality structures, with separate distributions for glycine, proline and other
  residue types (its papers were not opened for this version). A residue's class here can differ
  from MolProbity's. Use these classes as a rough sketch, never as validation.
- **Glycine is not classified.** It is counted in `glycine_residues` and left out of the favored,
  allowed and outlier shares. Version 0.1.2 called every glycine "favored" by rule.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **Degenerate geometry is reported, never turned into an angle** (issue #5).
  - The angle is undefined when atoms coincide, or when the first or last bond lies along the
    middle bond (collinear atoms, where the cross products are zero and `atan2` would read
    rounding noise).
  - Such an angle goes in `degenerate` with its residue, the angle's name and the reason, and the
    residue is left out of the shares. `degenerate_residues` counts residues whose $\phi$ or
    $\psi$ is undefined.
  - When no residue has both angles, the run is refused with the first reason.
  - Thresholds (conventions of this instrument, from no reference):
    - a bond shorter than $10^{-6}$ of the longest of the three counts as coincident atoms;
    - a bond angle within 1° of 0° or 180° counts as collinear.
  - 0.1.2 returned NaN (and dropped the residue silently) for a zero middle bond. For collinear
    atoms it returned a number: a collinear C-N-CA gave $\phi = 0°$ and an "outlier".
- **One convention at the branch cut.** Angles lie in $(-180°, 180°]$.
  - A planar trans arrangement makes the sine term of `atan2` an exact zero, whose sign decides
    between +180° and −180°. Both are reported as +180°. Zero is always +0.
  - The boxes treat exactly +180° and exactly −180° as the same direction. They do not wrap
    beyond that: the sheet box runs from φ = −180° to −50°, so φ = −179.9° is inside it and
    φ = +179.9° is not, although the two are 0.2° apart.
  - 0.1.2 read one fully extended planar residue as $\phi = +180°$, $\psi = -180°$, which put it
    outside the sheet box, so it became an "outlier" (known answer 2).
- **Chain breaks.** Two residues are bonded only when C$_{i-1}$-N$_i$ is at most 2.0 Å (a peptide
  bond is about 1.33 Å). 0.1.2 computed $\phi$ and $\psi$ across gaps in the chain.
  `chain_breaks` counts the breaks.
- **Insertion codes.** Residues are keyed by chain, number and insertion code, in file order.
  0.1.2 merged 52 and 52A into one residue.
- **Strict reading of the file.** Several models are refused. So are unreadable coordinates and
  an atom listed twice. For alternate locations, the first one listed is kept
  (`alt_locations_dropped` counts the others).
- **New readings:** `assessed_residues`, `glycine_residues`, `degenerate_residues`,
  `chain_breaks`, `alt_locations_dropped`, and the `degenerate` list.
- **Unchanged:** the angle formula. Wherever 0.1.2 gave a finite angle off the branch cut, 0.2.0
  gives the same bits.

## Version 0.2.1 (11 December 2026): the refusal is a known answer

- The program is unchanged. Two known answers now check the refusal when every residue is
  degenerate (coincident atoms, and collinear atoms), with the text of the reason.
- **Needs a kernel newer than 0.2.3.** These are refusal cases (`expect_refusal`), which Invntr
  0.2.3 cannot read: it refuses to admit or install this version. So 0.2.1 cannot be listed on
  the registry until the next kernel release; 0.2.0 stays as it is.

## What a second witness should check

1. **The sign convention against a reference.** The IUPAC-IUB 1970 rule says a clockwise turn of
   the far bond, seen along the middle bond, is positive. The only check here is a right-handed
   helix reading $\phi \approx -60°$. A witness should build a known left-handed and a known
   right-handed case and confirm the signs, ideally against a published structure's angles.
2. **Real structures, not toy fragments.** Every known answer uses a few hand-placed atoms. A
   witness should run a PDB entry whose $\phi/\psi$ are tabulated elsewhere and compare residue
   by residue. No such published table was opened for this version.
3. **The thresholds.**
   - The 1° collinearity and the 2.0 Å peptide-bond limits are judgment calls.
   - A residue whose bond angle is 1.5° off straight still gets an angle, but it is decided to
     within a few degrees by 0.001 Å coordinate rounding.
   - A cis peptide (ω ≈ 0°) is read like any other.
4. **The boxes.** They overlap MolProbity's favoured regions only roughly. They do not wrap round
   ±180°: φ = +179.9° falls outside the sheet box while φ = −179.9° falls inside. Glycine, proline and
   pre-proline residues have their own real distributions that this instrument does not know.
5. **File-reading corner cases.**
   - A blank chain ID is read as chain A, so a file mixing blank and "A" chains merges them.
   - Residues of one chain split into two places in the file are refused.
   - HETATM residues (for example selenomethionine, MSE) are not backbone here.
6. **Signed zeros.** Known answer 2 sits exactly on the cut. A witness should also try the mirror
   image, whose zero has the other sign (unit test
   `dihedral_checked_puts_the_cut_at_plus_180_and_zero_at_plus_0`).

## Known answers (9 cases)

All were fixed before the new code ran, from hand geometry. Cases 2-7 were first run on the 0.1.2
binary. Case 2 failed there on $\psi$ (−180) and on the class (outlier). Case 3 failed by evaluating
the collinear residue. Case 5 failed by measuring across the 10 Å gap. Case 6 was refused. Cases 4
and 7 failed only on readings 0.1.2 did not have.

1. Exact helix fragment: $\phi = -60°$, $\psi = -45°$ (kept from 0.1.2).
2. Planar trans fragment on the cut: $\phi = \psi = +180°$, sheet, favored. Trans is checked by
   hand: the end atoms lie on opposite sides of the middle bond's line.
3. Collinear C(1), N(2), CA(2): $\phi$ of B2 is degenerate; only A2 is evaluated.
4. Coincident N and CA: both angles of B2 are degenerate, each with its reason.
5. Chain break of 10 Å: nothing is computed across it.
6. Insertion code 52A: the helix numbered 52, 52A, 53 gives the angles of case 1 for 52A.
7. Glycine: counted, not classified; the favored share is null.
8. Every residue degenerate, coincident atoms: the run is refused, and the reason names A2's
   $\phi$ and the zero bond (0.2.1).
9. Every residue degenerate, collinear atoms: refused, the reason names A2's $\phi$ and the
   straight bond angle at N (0.2.1).

Unit tests in `packs/science/src/linalg.rs` cover `dihedral_checked`:
- it matches the old function bit for bit off the cut;
- +180 and +0 on the cut;
- each refusal, including a bond 0.5° off straight and NaN coordinates.

## Cross-check on real files (reported, not known answers)

0.1.2 and 0.2.0 were both run on crambin (PDB 1CRN), deoxyhaemoglobin (PDB 4HHB, as PDB and as
mmCIF) and an AlphaFold model of haemoglobin alpha (AF-P69905-F1, v6). Neither refused a file. The
evaluated residues and the helix and sheet shares are identical; no residue is degenerate and no
chain is broken. The favored share changes only because glycine is now left out of it: 1CRN
86.36% → 85.00% (4 glycines), 4HHB 84.63% → 83.46% (40), AF-P69905 88.57% → 87.97% (7).

## Sources

- IUPAC-IUB Commission on Biochemical Nomenclature, "Abbreviations and symbols for the description
  of the conformation of polypeptide chains", Biochemistry 9 (1970) 3471 (the definitions of
  $\phi$, $\psi$, $\omega$ and the sign rule; not re-opened for this version).
- No code was read from MolProbity, PROCHECK, Biopython or any other implementation.
