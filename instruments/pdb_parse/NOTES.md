# `pdb_parse`: inventory of a structure file

The instrument reads one model of a PDB or mmCIF file. It gives:
- the number of chains and residues, and each chain's one-letter sequence in file order;
- ATOM, HETATM and water atom counts;
- the centre of mass, radius of gyration and bounding box of every atom except waters, each atom
  weighted by the standard atomic weight of its element.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **Masses.**
  - 0.1.2 weighed every element it did not know (Se, Mn, Cu, Ni, Co, ...) as carbon, without
    saying so.
  - 0.2.0 takes the abridged standard atomic weights of CIAAW for all 84 elements that have one,
    plus deuterium (D). It refuses an element with no weight.
  - The 13 elements 0.1.2 did know have the same values as CIAAW, so their readings are
    unchanged.
- **Element from the atom name.** When columns 77-78 are blank, the element is read from the
  atom name:
  - column 13 blank or a digit: the letter in column 14 (" CA " is carbon, "1HG1" hydrogen);
  - a name of two letters in columns 13-14: that two-letter element ("CA  " is calcium, "HG  "
    mercury);
  - a longer name starting in column 13: in an ATOM record, a hydrogen or deuterium when it starts
    with H or D (only hydrogens have such names in standard residues: "HG11" of Val is not
    mercury, known answer 7); anything else, such as a HETATM "FE1 ", is refused as ambiguous.
  0.1.2 took the first letter, which made calcium a carbon (known answer 3).
- **Waters are left out** of the centre, $R_g$ and box, and counted in `water_atom_count`. In 0.1.2
  one water 100 Å away moved $R_g$ from 2.69 Å to 74 Å (known answer 5).
- **Residues** are keyed by number and insertion code, in file order. 0.1.2 merged 52 and 52A and
  sorted residues by number (known answer 4). Chains are now listed in file order, not sorted.
- **Strict reading** (shared with `ramachandran`, `contact_map` and `plddt_analyze`; see
  `packs/science/src/pdb.rs`, `parse_structure_checked`):
  - Refused: several models, an unreadable coordinate or residue number, and an atom listed twice
    without an alternate-location letter.
  - mmCIF: refused when an `_atom_site` loop's values do not fill its columns, or when it uses a
    `;` text field. Values are read as a stream, so a row may run over several lines (known
    answer 6). 0.1.2 dropped such a row silently.
  - mmCIF coordinates written as `?` were read as 0 by 0.1.2; now they are refused.
  - Of several alternate locations, the first listed is kept (`alt_locations_dropped`). 0.1.2
    kept only blank, A or 1, so an atom present only as "B" vanished.
- **Outputs now declared:** `center_of_mass_A` and `bbox_size_A` (printed by 0.1.2 but missing from
  the manifest). **New:** `water_atom_count`, `unknown_residue_count`, `alt_locations_dropped`.

## What a second witness should check

1. **A real entry against the PDB's own numbers.** For example, compare a deposited entry's
   residue count and sequence with its SEQRES or `_entity_poly` record.
   - This instrument reports only residues that have coordinates.
   - Unknown residue names become X; selenomethionine (MSE) becomes M, but only as an ATOM record.
2. **The mass table.** Compare `ATOMIC_WEIGHTS` in `packs/science/src/bin/bench-pdb-parse.rs` with
   CIAAW's current abridged table. CIAAW revises values now and then; the copy is dated
   11 December 2026.
3. **What "every atom except waters" includes.** Ligands, ions and hydrogens are included.
   Hydrogens are light but present in some files and absent from others, so $R_g$ of the same
   protein differs between such files. Only HOH, WAT, H2O and DOD count as water.
4. **Occupancy is ignored.** Every kept atom is weighted fully, even at occupancy 0.5.
5. **File corner cases not tested here:**
   - residue numbers above 9999 written in hybrid-36 (refused as unreadable; atom serial numbers
     are not used for anything);
   - a blank chain ID, read as "A" and so merged with a real chain A;
   - a residue name with an alternate location of a different residue type: only the first is
     kept.

## Cross-check on real files (reported, not known answers)

0.1.2 and 0.2.0 were both run on crambin (1CRN, PDB and mmCIF), deoxyhaemoglobin (4HHB, PDB and
mmCIF) and an AlphaFold model (AF-P69905-F1). Neither refused a file, and each run took under
0.2 s. Atom, chain and residue counts agree throughout. $R_g$ is unchanged for 1CRN (9.603 Å) and
the AlphaFold model (14.683 Å). For 4HHB it moves from 23.584 to 23.531 Å, because its 221 water
atoms are now left out.

## Known answers (7 cases)

All were fixed before the new code ran. Values come from closed forms computed by a separate
script, with no use of this program. Cases 3-6 failed on the 0.1.2 binary:
- case 3 placed the centre at 1.0 Å (calcium weighed as carbon);
- case 4 gave 2 residues;
- case 5 gave $R_g = 74.07$ Å;
- case 6 dropped the split row and gave $R_g = 0$.

1. Four C-alpha atoms on a 3.8 Å square: $R_g = 1.9\sqrt2$ (kept from 0.1.2).
2. C and O 1.2 Å apart: centre $x = 1.2\,m_O/(m_C+m_O)$, $R_g = 1.2\sqrt{m_C m_O}/(m_C+m_O)$, with
   CIAAW $m_C = 12.011$ and $m_O = 15.999$.
3. C-alpha and calcium 2 Å apart, element columns blank: the same two-body forms with
   $m_{Ca} = 40.078$.
4. Residues 52, 52A and 53: three residues, sequence AGS.
5. The square of case 1 plus a water 100 Å away: $R_g$ unchanged, one water counted.
6. Case 2 written as mmCIF, with quoted atom names and one row over two lines: the same centre
   and $R_g$.
7. A Val CB carbon and its HG11 hydrogen 1.0 Å apart, element columns blank: the hydrogen is
   weighed as H (1.008), not mercury. This case passes on 0.1.2, which took the first letter; it
   guards a rule that an earlier draft of 0.2.0 got wrong.

## Sources

- CIAAW, Abridged Standard Atomic Weights, https://www.ciaaw.org/abridged-atomic-weights.htm (read
  11 December 2026); deuterium's mass is the 2H isotope mass already in `packs/science/src/iupac.rs`.
- wwPDB, Atomic Coordinate Entry Format v3.3 (ATOM record columns and the atom-name alignment rule),
  and the mmCIF dictionary's `_atom_site` items. These are recalled; they were not re-opened for
  this version.
- No code was read from Biopython, Gemmi or any other reader.
