# `backbone_build`: a protein backbone from $\phi$, $\psi$, $\omega$

The instrument places N, CA, C and O one atom at a time from bond lengths, bond angles and
dihedrals (internal coordinates). It then measures every bond, angle and dihedral back from the
atoms, with a separate routine, and reports the helix screw when the chain is regular.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

Issue 5. Dihedrals are now measured with `dihedral_checked` (in `packs/science/src/linalg.rs`)
instead of the unguarded `dihedral_deg`.

- **The ±180° seam.** 0.1.2 reported a planar trans angle as +180 or −180, decided by the sign of
  a rounding zero. A chain built with $\omega = 180°$ could read back −180 at one residue and +180
  at the next. 0.2.0 reports angles in $(-180, 180]$, so a planar trans angle is always +180
  (known answer 8). A planar cis angle that comes out as an exact −0 is reported as +0.
- **Collinear atoms are refused.** If two of a dihedral's bonds are within 1° of straight, the
  angle is not defined and `atan2` would read rounding noise. 0.2.0 reports null in `built`, puts
  the angle, residue and reason in the new reading `dihedral_refusals`, sets `geometry_ok` to false
  and adds a warning.
  **No input the schema allows reaches this.** Every bond angle is held to 90° to 150°, so three
  bonded atoms are never near straight. The refusal is checked by a unit test in the program
  (`cargo test --bin bench-backbone-build`; a second unit test checks a planar trans angle reads
  +180), not by a known answer: a known answer through the instrument is not possible without
  widening the bounds, and that was not done.
- **Every other reading is unchanged, bit for bit.** 73 inputs (the 7 old known answers, the 6
  presets on a 20-residue chain, and 60 random chains of 2 to 30 residues with angles on and off
  the seam) were run through 0.1.2 and 0.2.0. The raw `result.json` and every file in `out/` were
  compared as bytes. 19 cases were identical. The other 54 differed only where 0.1.2 printed
  exactly −180.0 and 0.2.0 prints 180.0 (168 readings in all, in `built` and in `residues.csv`),
  plus the new empty `dihedral_refusals`. The PDB, `atoms.csv` and the scene were identical in all
  73. No dihedral was refused.

## What a second witness should check

1. **The seam in other places.** Known answer 8 checks three $\omega$ and two $\phi$ on the seam.
   A witness should check that no reading anywhere (`built`, `residues.csv`) is ever −180, over
   many chains with angles at exactly ±180.
2. **Near the seam, not on it.** A measured −179.99999999999997 is a true reading of a requested
   180 (the build rounds), and stays negative. `residues.csv` prints it with 6 decimals as
   −180.000000. A witness comparing CSV text should compare angles modulo 360.
3. **The refusal itself.** It cannot be reached through the schema (bond angles 90° to 150°). A
   witness who wants to see it must run the unit test, or call `dihedral_checked` on four
   collinear points.
4. **The 1° threshold.** It is this lab's convention, not taken from a reference. A dihedral whose
   bond angle is 179.5° would be refused; one at 178° is measured. How large the rounding error is
   just inside the threshold was not tested.
5. **Long chains.** The longest known answer has 20 residues. Rounding grows along the chain: a
   witness should check `max_dihedral_error_deg` and the helix screw for 500 residues.
6. **The textbook figures.** Known answer 3 compares with two-figure textbook values (3.6 residues
   per turn, 1.5 Å rise) at a loose tolerance. The exact screws (known answers 4 and 5) come from a
   separate Denavit-Hartenberg calculation, not from a published table.

## Known answers (8 cases)

Cases 1 to 7 are from 0.1.2 and pass on both programs. Case 8 is new; it was fixed before the new
code ran and fails on 0.1.2.

1. CA-CA = 3.803955 Å for any trans chain (1-4 distance law), O-C-N = 123°.
2. Dihedrals, bonds and angles measured back equal the request to $10^{-9}$, with a cis $\omega$.
3. Alpha helix: textbook 3.6 residues per turn, 1.5 Å rise, right-handed.
4. Alpha helix exact screw: 99.472976°, 3.619073 residues per turn, 1.551353 Å.
5. Polyproline II exact screw: left-handed, −120.305257°.
6. Fully extended chain: a planar zigzag, rise 3.642566 Å, 2 residues per turn.
7. Cis peptide: CA-CA = 2.771384 Å.
8. **On the seam.** GGGG with $\phi = 180°$, $\psi = -60°$, $\omega = 180°$: every $\omega$ and
   $\phi$ measured back is +180 (the request, in the range $(-180, 180]$ this instrument states),
   $\psi = -60$, `geometry_ok` true. 0.1.2 read $\omega_2$ as −180.

## Sources

- IUPAC-IUB Commission on Biochemical Nomenclature, Biochemistry 9 (1970) 3471: $\phi$, $\psi$,
  $\omega$ and the sign rule (recalled, not re-opened). The range $(-180, 180]$ is this
  instrument's convention.
- The measuring routine is `dihedral_checked`, written fresh in this lab with its own unit tests;
  no code was read from another implementation.
