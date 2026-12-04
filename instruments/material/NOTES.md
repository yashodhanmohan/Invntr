# P4 `material`: notes for the master

Built 2026-11-21 by the P4 agent. Work is uncommitted. Lab: `lab/agents/P4` (study cards `P4-HV1`,
`P4-arm`). Files: `instrument.json`, `run.py` (stdlib only, no dependencies), `library.json`
(values as printed, with document and page), and this file.

## What it does

- `action=library material=<id>`: a built-in material. Every value is stored as printed (value,
  unit, basis, grain direction, table, printed page and PDF page) and converted to SI at run time
  by exact definitions (lbf 4.4482216152605 N, in 0.0254 m, lb 0.45359237 kg). Basis (A/B) and
  direction (L/LT) are inputs. The `notes` reading says when it fell back to another basis or direction.
- `action=record`: outside values with a source (URL or document, where, date read, trust
  high/medium/low, note). Validated: units, plausible ranges, yield ≤ ultimate. Low trust gives
  a warning and `ok: false`. `fatigue_test` carries the trust into `action=endurance`.
- `action=endurance`: design endurance from a test value. Each factor is a part/test ratio with
  its formula and source: Goodman mean stress, life, surface, size, loading, temperature, other,
  and reliability. Life changes need a model (Basquin slope, flat, or a stated factor) with a
  source, or the run is refused. `assumption: true` turns the life step into a warning.
- Readings for other instruments: `E_Pa` (strip), `arm_material` (arm: whole object by
  reference, checked in the arm case), `ultimate_MPa`, `yield_MPa`, `design.endurance_MPa` (fatigue: checked in the HV-1 case).

## Sources kept in `library.json` (rule 4)

| Source | Statement / licence | Why it may be kept | Used for |
|---|---|---|---|
| MIL-HDBK-5J, *Metallic Materials and Elements for Aerospace Vehicle Structures*, DoD, 31 Jan 2003 | Cover: "DISTRIBUTION STATEMENT A. Approved for public release; distribution is unlimited." US Government work. | Public domain, public release | AISI 301 (5 tempers), Table 2.7.1.0(b), p. 2-223 (PDF 277). 7075-T6 sheet 0.040-0.125 in, Table 3.7.6.0(b1), p. 3-371 (PDF 673). Ti-6Al-4V annealed sheet, Table 5.4.1.0(b), p. 5-53 (PDF 945). 6061-T6 sheet, Table 3.6.2.0(b1), p. 3-264 (PDF 566). Drawn tube, (c1), p. 3-267 (PDF 569). Extrusion, (g), p. 3-272 (PDF 574). S-N law, Fig. 3.6.2.2.8, p. 3-289 (PDF 591). |
| NASA TN D-2899, Illg and Castle, July 1965 (NTRS 19650019034) | NTRS: distribution PUBLIC, copyright determination GOV_PUBLIC_USE_PERMITTED | US Government work | AISI 301, 50 % cold reduced: Table I (PDF p. 16). Unnotched fatigue points, Table IV(d), p. 21 (PDF p. 23), all 35 rows transcribed. Each printed MN/m² matches ksi × 6.894757 to within 1.1, checked by a selftest. |

**Your call (rule 3):** the MIL-HDBK-5J PDF came from everyspec.com, a mirror. The primary host,
DLA ASSIST, needs a login. The distribution statement is printed on the document itself.
MIL-HDBK-5 was cancelled in 2006. Its successor, MMPDS, is copyrighted and not used here.

Provenance rows (data, not code):

```
library.json | MIL-HDBK-5J (DoD, 2003-01-31) | Distribution A, public release | everyspec.com copy, read 2026-11-21 | values transcribed as printed, pages cited per row
library.json | NASA TN D-2899 (Illg, Castle, 1965) | US Gov, NTRS GOV_PUBLIC_USE_PERMITTED | ntrs.nasa.gov 19650019034 | Table I, Table IV(d) transcribed
```

## Cited but not stored

- Budynas and Nisbett, *Shigley's Mechanical Engineering Design*, 8th ed., McGraw-Hill
  (copyright). Read from the publisher's free sample chapter 7:
  `highered.mheducation.com/sites/dl/free/0070668612/365766/chapter07.pdf`.
  - **Selftest:** reproduces the numbers of Example 7-1 (pp. 358-359), not its text.
  - **Code:** carries four empirical constants from its equations:
    - k_a = 2.70 S_ut^-0.265 (kpsi), printed in Example 7-1.
    - The same in MPa, 4.51, confirmed by a solution-manual search result, not by a page I read.
    - k_b = (d/0.30)^-0.107 and (d/7.62)^-0.107.
    - k_e = 1 - 0.08 z.
  - The 2.79-51 mm range of k_b and the 1400 MPa cap on S'e = 0.5 S_ut are from recall. **Rule-4 call
    for you:** these are formulas (facts), not a transcribed table. Other surface finishes (ground,
    hot-rolled, forged), the axial and torsion load factors and the temperature polynomial are left
    out because I could not check them against a page. They enter as `factor` with a source.
- NIST/SEMATECH e-Handbook 1.3.6.7.1 (standard normal table): cited for the expected z values in
  the selftests. The instrument computes z from `statistics.NormalDist`.
- Smaga, Boemke, Eifler, Beck, *Metals* 12 (2022) 1877, doi:10.3390/met12111877. Cited in the HV-1 endurance run's assumption text only, no data taken. Its licence was not checked: the MDPI page refused
  the script.

## Not open, read only (nothing stored in the repository)

- The Alleima 11R51 datasheet (supplier, © Alleima). Its values exist only in two lab records in
  `lab/agents/P4` (static, trust medium; fatigue, trust low), and in `lab/agents/P4/cases.sh`, which
  re-runs both named cases. Both are in the ignored lab. They are kept out of this file, the
  manifest and the code.

## Looked for, not sourced openly

- **Polymers.** No public-release handbook could be read. DTIC refuses scripted downloads (it
  returns HTML), so MIL-HDBK-755 status is unknown. NBS Monograph 132 and a NIST GOVPUB were not
  checked. The library has no polymers.
- **1.4310 / AISI 301 in spring tempers (tensile about 1700 MPa and up).** MIL-HDBK-5J stops at
  full hard (A-basis Ftu 174 ksi). No open fatigue data for thin spring strip, and no open S-N slope
  for 301 past 10^7 cycles.
- **Gigacycle fatigue of 301.** Only the qualitative 347 result above.
- **More metals.** The library has AISI 301 (5 tempers plus NASA's 50 % CR), 6061-T6 (sheet, drawn
  tube, extrusion), 7075-T6 sheet and Ti-6Al-4V annealed sheet. Carbon and alloy steels (4130,
  4340) are in MIL-HDBK-5J and can be added the same way.
- **A worked example of the temperature, load and size factors on one page.** Only Example 7-1
  (surface, size, reliability) could be read.

## Admission (13 cases, all pass in `lab/agents/P4`; run ids in the final report)

Numbering below is by topic, not by case order.

1. Library read-back, 301 full hard (printed values, exact conversion, page string, statement).
2. Library read-back, 6061-T6 drawn tube as `arm_material`.
3. 6061-T6 S-N law of Fig. 3.6.2.2.8 at 10^7 cycles, R = -1.
4. TN D-2899 Table IV(d): 35 points, 5 run-outs, units consistent.
5. Exact unit conversions (ksi, Msi, lb/in³; synthetic record), low trust flagged.
6. Reliability at 99 %: z = 2.326, k_e = 0.814 (printed values, ±0.0005).
7. Reliability at 99.9 %: z = 3.090.
8. Shigley 8th ed. Example 7-1:
   - k_a 0.787, k_b 0.870, k_e 0.814, each within ±0.0005.
   - Se 29.3 kpsi within ±0.11. The book multiplies factors already rounded to 3 digits; the
     unrounded chain gives 29.25. The case name says so.
9. Goodman conversion and Basquin life change, closed form (rel 1e-13).
10. Read-back: Ti-6Al-4V annealed sheet; 7075-T6 sheet at B basis, LT.
11. An assumed factor puts a warning on the run.
12. SI forms of k_a and k_b: 0.792 at 710 MPa, 0.858 at 32 mm. Expected values come from a
    solutions-manual quote in a search result, not from a page I read. The weakest-cited case.

## For BENCH.md (one line)

`| material | Material properties with the source of every value (open-source library, journalled records with trust), design endurance factors as a run | written for the Bench (roadmap P4) |`
