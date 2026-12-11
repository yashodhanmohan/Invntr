# `contact_map`: heavy-atom contacts between two groups

The instrument reads one model of a PDB or mmCIF file and compares two groups of atoms:
- **two chains**, when `chain_a` and `chain_b` are both given;
- otherwise **the protein** (ATOM records) against **its non-water HETATM groups**;
- or, if there are none, **the first two chains** in sorted order.

The reading `mode` says which was used. Hydrogens (H, D) and waters (HOH, WAT, H2O, DOD) are left
out of both groups. Every pair of atoms, one from each group, within `cutoff_A` is a contact.
Among the contacts it counts:
- **H-bond candidates:** N or O pairs within 3.5 Å. Distance only, no angles, no donor or acceptor
  check: a candidate, not an H-bond.
- **Salt-bridge atom pairs:** Asp OD1/OD2 or Glu OE1/OE2 with Lys NZ or Arg NE/NH1/NH2, within
  4.0 Å.
- **Clashes:** under 2.0 Å.

All three thresholds are common conventions, written in this program; no source is cited for them
here. Every count is of **atom pairs**: one Asp-Arg pair can make up to four salt-bridge pairs.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **`contact_count` counts every contact.** 0.1.2 returned the length of the listed contacts, which
  stops at 200, so any interface with more than 200 contacts read 200. The list still stops at
  200; `contacts_listed` says how many it holds.
- **Hydrogens are left out**, as the summary always claimed. In 0.1.2 a hydrogen 1.5 Å from a carbon
  was a contact and a clash.
- **Waters are left out of both groups.** 0.1.2 kept them in chain B (not chain A), so a bridging
  water counted as an interface contact on one side only.
- **The two chain groups are built the same way.** Both now include their chain's non-water HETATM
  groups; 0.1.2 left them out of chain A only.
- **Salt bridges by atom name.** 0.1.2 took any oxygen of Asp/Glu except the backbone "O", so the
  C-terminal OXT counted (known answer 5).
- **Refused, where 0.1.2 gave a number:**
  - `chain_a` equal to `chain_b` (0.1.2 compared the chain with itself, every atom with itself at
    0 Å: 25 "clashes" for 5 atoms);
  - only one of the two chains given (0.1.2 silently ignored it);
  - a chain with no heavy atoms (0.1.2 gave 0 contacts);
  - a cutoff that is not above 0 (0.1.2 gave 0 contacts).
- Interface residues and contact labels include the insertion code. The file is read strictly (see
  `pdb_parse` NOTES: several models refused, first alternate location kept).
- **New readings:** `mode`, `contacts_listed`.

## What a second witness should check

1. **A published interface.** No known answer here comes from a real complex with a published
   contact or salt-bridge list. A witness should take a complex whose interface residues are
   tabulated (PISA or a paper) and compare. The definitions differ by source, so expect
   differences and explain them.
2. **The H-bond candidate count is not an H-bond count.** Without angles or donor/acceptor roles,
   two backbone carbonyl oxygens 3.0 Å apart are a "candidate". It should never be quoted as a
   number of H-bonds.
3. **Histidine is never in a salt bridge here**, nor are phosphates, metal ions or the chain
   termini. A witness from a field where those matter should not read `salt_bridges` as complete.
4. **The default mode.** With no chains given, "non-water HETATM" includes every ion, sugar and
   buffer molecule, not just the ligand of interest. Modified residues stored as HETATM
   (selenomethionine MSE, phosphoserine SEP) also land in the hetero group, and then "contact"
   and even "clash" with the residues they are bonded to.
5. **The edges.** A contact at exactly `cutoff_A`, an H-bond candidate at exactly 3.5 Å and a salt
   bridge at exactly 4.0 Å are counted (≤). A clash at exactly 2.0 Å is not (<). Known answer 5
   puts one pair at exactly 3.5 Å, a distance exact in binary.
6. **Scale.** Every pair is compared. Two large chains (10,000 atoms each) mean $10^8$ distances.
   That is slow but correct; the run's time limit is 60 s.

## Cross-check on a real file (reported, not a known answer)

On deoxyhaemoglobin (PDB 4HHB), chains A and B, 0.1.2 printed 200 contacts; there are 265 (200
listed). The interface residues drop from 21/26 to 20/21 because waters assigned to the chains are
left out. With no chains given (protein against the haem groups) 0.1.2 printed 200 and 0.2.0
counts 788. The same numbers come from the PDB and the mmCIF file.

## Known answers (6 cases)

All were fixed before the new code ran, from hand distances chosen to be exact in binary. Cases
2-5 failed on the 0.1.2 binary: it read 200 contacts, 2 contacts and a clash, 2 contacts, and
3 salt bridges. Case 6 failed only on the new `mode` reading.

1. Asp OD1 and Lys NZ 3.2 Å apart: 1 contact, 1 salt bridge, 1 H-bond candidate (kept from 0.1.2).
2. 15 × 15 carbons, every pair within 4.5 Å (largest $\sqrt{3.5^2 + 2.5^2} = 4.30$ Å): 225
   contacts, 200 listed.
3. A hydrogen 1.5 Å from a carbon is ignored; the C-C contact at 4.0 Å is the only one.
4. A water 3.0 Å away is ignored; a ligand carbon of the same chain at 4.0 Å counts.
5. Arg NH1 3.0 Å from Asp OD1, exactly 3.5 Å from OD2 and $\sqrt{13}$ Å from OXT: 3 contacts,
   2 H-bond candidates, 2 salt-bridge pairs.
6. No chains given: the protein against its ligand, with a water nearer than the ligand ignored.

## Sources

No published method is implemented beyond distance tests; the thresholds are this program's own.
No code was read from any other implementation.
