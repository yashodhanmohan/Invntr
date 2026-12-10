# `rna_fold` — RNA Secondary Structure Prediction (Turner 2004)

## Overview

`rna_fold` predicts RNA secondary-structure thermodynamics under the **Turner 2004** nearest-neighbor energy model (Mathews et al. 2004; Lu, Turner & Mathews 2006; Turner & Mathews 2010). For a single-strand RNA sequence of length $N \in [1, 600]$ at temperature $T \in [273.15, 373.15]\,\mathrm{K}$, it computes:

1. The **minimum free energy (MFE)** $\Delta G_{\mathrm{MFE}}$ and deterministic dot-bracket secondary structure via $O(N^3)$ Zuker–Stiegler dynamic programming.
2. The exact equilibrium **partition function** $Q = \sum_S e^{-\Delta G(S)/(RT)}$, ensemble free energy $\Delta G_{\mathrm{ens}} = -RT \ln Q$, MFE Boltzmann probability $p_{\mathrm{MFE}} = e^{-(\Delta G_{\mathrm{MFE}} - \Delta G_{\mathrm{ens}})/(RT)}$, symmetric base-pair probability matrix $P_{ij}$ ($\sum_j P_{ij} \le 1$), ensemble diversity $\sum_{i<j} 2 P_{ij}(1 - P_{ij})$, centroid structure ($P_{ij} > 0.5$), and maximum expected accuracy (MEA, $\gamma = 1$) structure via $O(N^3)$ overflow-safe McCaskill inside–outside dynamic programming.

All runtime transcendental math (`exp`, `log`) uses `libm = "=0.2.15"` directly (zero OS `libm` symbols in the compiled binary) for cross-machine reproducibility.

## Licence and Data Provenance

The whole package — Rust code **and** the parameter tables in `src/tables/*.tsv` — is `MIT OR Apache-2.0`.

The parameter tables are this package's own transcription of **published measured and fitted values** (facts) from the Nearest Neighbor Database (NNDB) and the papers it cites. The file format (`KEY<TAB>dG37<TAB>dH`, one parameter per line, keys in standard `5'TOP/3'BOTTOM` duplex notation, a `# block:` / `# source:` header in front of every block) is our own design. No RNAstructure, ViennaRNA or other GPL code or data file is included or was used to build the tables.

How the tables were made (2026-12-10):

1. The NNDB "RNA (Turner 2004)" pages and the HTML parameter pages they link were downloaded from `https://rna.urmc.rochester.edu/NNDB/` and read.
2. NNDB also offers plain-text parameter files (`.txt`, and `turner_2004.zip`) under a directory named `turner_2004_rnastructure`. The NNDB download page states **no licence** for them, so they were **not used**. Five of them were fetched once only to look for a licence statement (none found; their byte sizes equal the RNAstructure files) and were deleted unread.
3. A scratch parser (not shipped) read the numbers from the NNDB **HTML** pages and wrote them in the new format. Where NNDB gives a value only in prose or a small table, it was entered by hand with its page cited in the block header.
4. The transcription was checked against the NNDB worked examples. Every printed term that belongs to a table family in this package (stacks, end terms, terminal mismatches, dangles, hairpin/bulge/internal initiations and bonuses, special loops, the 2×2 loop value) was found in the new tables with the printed value. Totals the program reproduces (asserted in the unit tests, ΔG and where printed ΔH): hairpin §5.3 Examples 1–5, the 2×2 and 1×5 internal-loop duplexes and the 2×3 loop term of §7.3, the 3-nt bulge duplex of §6.3, the dangling-end duplex of §3.1. Totals **not** reproduced, by design: the GU §2.1 example ($-3.62$, needs the GGUC/CUGG context value, ruling 6), bulge §6.3 Example 1 ($-2.7$, includes the $-RT\ln 3$ states term, see Loop Energy Components item 3), and the multibranch §9.3 and exterior §10.3 totals (they use coaxial stacking and the NNDB evaluation-only multibranch model). The 1×1 and 2×2 tables were also checked for 180° rotation symmetry (0 mismatches in 576 and 9216 entries).
5. Only **after** the tables were complete were they compared programmatically with the 30 removed RNAstructure 6.6 files (see "Comparison with the removed RNAstructure tables" below).

Caveat on independence: the NNDB HTML pages for `int11`, `int21`, `int22` and the terminal mismatches are rendered in the same row/column arrangement as RNAstructure's files (they are published by the same laboratory). We took only the numbers. Because of the common origin, agreement between our tables and the old files for these families is **not** independent evidence of correctness; the independent checks are the NNDB worked examples, the rotation symmetry, and the Mathews et al. (2004) 1×1 model (e.g. an A-U/A-U-closed 1×1 loop $= 0.5 + 2 \times 0.7 = 1.9$, as printed).

### Table families and sources

| File | Contents | Source (as read) | Transcription |
| --- | --- | --- | --- |
| `helix.tsv` | 10 Watson–Crick stacks, 11 stacks with GU pairs, per-AU/GU end term, intermolecular initiation | NNDB `turner_2004_watson_crick_stack.htm` (Xia et al. 1998) and `turner_2004_gu_pair.htm` | parser, 2-decimal values as printed |
| `dangles.tsv` | 3' and 5' dangling ends on all six pairs, ΔG and ΔH | NNDB `turner_2004_dangle.html` | parser |
| `terminal_mismatch.tsv` | terminal mismatches on all six pairs (96 entries), ΔG and ΔH | NNDB `turner_2004_terminal_mismatch_dg.html`, `_dh.html` | parser |
| `hairpin.tsv` | initiation n = 3–9, extrapolation factor 1.75 (on RT), UU/GA and GG first-mismatch bonuses, special GU closure, C3 and all-C penalties, 22 special hairpins | NNDB `turner_2004_hairpin_initiation.htm`, `turner_2004_hairpin_mismatch.htm`, `turner_2004_special_hairpin.htm`, hairpin page §5.4; cross-read with Mathews et al. 2004 Tables 1–2 and Lu et al. 2006 Tables 1–2 | parser + hand (extrapolation) |
| `bulge.tsv` | initiation n = 1–6, extrapolation factor 1.75 (on RT), special C bulge | NNDB `turner_2004_bulge_loop.html`, bulge page §6.1–6.2; Lu et al. 2006 Table 3 | parser + hand |
| `internal.tsv` | generic-loop initiation n = 4–6, extrapolation 1.08, asymmetry, AU/GU closure, 1×(n−1), 2×3 and "other" first-mismatch terms | NNDB `turner_2004_internal_loop.htm`, internal-loop page §7.2 | parser + hand |
| `int11.tsv` | all 576 1×1 loops (closure included) | NNDB `turner_2004_int11_dg.html`, `_dh.html` | parser |
| `int21.tsv` | all 2304 1×2 loops (closure included) | NNDB `turner_2004_int21_dg.html`, `_dh.html` | parser |
| `int22.tsv` | all 9216 2×2 loops (closure included) | NNDB `turner_2004_int22_dg.html`, `_dh.html` | parser |
| `multibranch.tsv` | linear multibranch $a$, $b$, $c$ for dynamic programming | Mathews et al. 2004 PNAS, Methods (ΔG); Lu et al. 2006 NAR, Table 7 footnote (ΔH) | hand |

Papers opened and read for this work: Mathews et al. 2004 (PMC409911, full text incl. Tables 1–3 and the multibranch equation image), Lu, Turner & Mathews 2006 (PMC1635246, full text incl. Tables 1–7), Turner & Mathews 2010 (PMC2808915). **Not opened** (cited only via NNDB): Xia et al. 1998, the Mathews 2004 supporting information, and the internal-loop measurement papers behind the 1×1/1×2/2×2 tables (listed in NNDB §7.5, e.g. Kierzek, Burkard & Turner 1999; Schroeder & Turner 2000; Wu, McDowell & Turner 1995).

### Source conflicts and the rulings taken

Ruling order: NNDB (Turner & Mathews 2010) is the canonical compendium of the Turner 2004 set; where NNDB is silent, the primary paper is used.

1. **Multibranch loop (dynamic programming).** NNDB §9 gives the structure-evaluation model ($a = 9.25$, $b = 0.91$ on *average asymmetry*, $c = -0.63$, strain term), which a DP recursion cannot express. Mathews et al. 2004 state the DP model as $\Delta G^\circ_{37} = a + c \times (\text{number of branching helices})$, give the experimental region $a = 9.3 \pm 0.9$, $c = -0.6 \pm 0.2$, and: *"The maximum accuracy of folding was found for a = 9.3 kcal/mol and c = −0.9 kcal/mol."* Lu et al. 2006 (Table 7 footnote): ΔH $a = 30.0$, $c = -2.2$ "in the dynamic programming calculation". **Used: ΔG $a = 9.3$, $b = 0$, $c = -0.9$; ΔH $a = 30.0$, $b = 0$, $c = -2.2$.** (The previous build used $c = -0.6$.) Only the PMC rendering of Mathews 2004 could be opened (the PNAS PDF returned 403), so this sentence was confirmed from one rendering (text and equation image). The removed RNAstructure 6.6 `rna.miscloop.dg` carried $9.3, 0, -0.6$ on both its "multibranched loops" and "efn2 multibranched loops" lines (ΔH $30.0, 0, -2.2$ on both), i.e. it used the experimental-centre $c$ for folding; no published source we read states that choice. This is the largest single change in predicted energies ($-0.3$ kcal/mol per helix of every multibranch loop).
2. **Generic internal-loop first-mismatch terms.** NNDB prints "other" loops GG $-1.2$, UU $-0.7$ (ΔH $+2.8$, $-5.8$) and 2×3 GG $-0.8$, UU $-0.4$, the same as Mathews 2004 Table 3. Lu et al. 2006 Table 6 ("updated" ΔG) gives other GG $-1.0$, UU $-0.6$, 2×3 GG $-0.7$. **Used: NNDB.** NNDB's own 2×3 worked example (§7.3, Example 3) uses $-0.8$ for the 2×3 GG term, so NNDB is internally consistent.
3. **Internal-loop initiation.** Mathews 2004 Table 3: $n = 5$: 2.1, $n = 6$: 1.9; Lu 2006 Table 6 and NNDB: 2.0 and 2.0 (extrapolation from 2.0). **Used: NNDB** (= Lu 2006).
4. **Special hexaloop sequence.** Mathews 2004 Table 2 prints `ACAGUUCU` (1.8); NNDB and Lu 2006 Table 2 print `AcaguguU` (1.8 / −15.4). **Used: NNDB/Lu (`AcaguguU`).** Mathews 2004 Table 2 also lacks `CuuugG`, which NNDB and Lu 2006 list (3.7 / −6.8); **used**.
5. **5'GG/3'UU stack.** NNDB prints `+0.47 (−0.5)`: measured +0.47, *"set to −0.5 kcal/mol for secondary structure prediction to optimize accuracy"*. **Used: −0.5** (ΔH −13.47).
6. **5'GGUC/3'CUGG context (−4.12 / −30.80 for three stacks).** This is not a pairwise stack and cannot be expressed in the per-stack table or evaluated locally in the $O(N^3)$ recursion. **Not applied**: 5'GU/3'UG always uses the general +1.29 / −14.59. (The previous build did not apply it either.)
7. **Asymmetry cap.** No Turner 2004 source we read (NNDB §7.2, Mathews 2004, Lu 2006) caps the asymmetry term. **Used: $0.6 \times |n_1 - n_2|$ with no cap.** (The previous build capped it at 3.0, a value the old files carried.)
8. **AU/GU end term precision.** NNDB/Xia 1998 print 0.45 / 3.72; Mathews 2004's prose says "0.5". **Used: 0.45 / 3.72** (the printed table value, used in every NNDB worked example).
9. **Gas constant in the extrapolations.** NNDB §6.1 writes $R = 1.987 \times 10^{-3}$; the program uses CODATA 2018 $R = 8.31446261815324/4184$ everywhere (difference $< 2 \times 10^{-5}$ kcal/mol in $1.75RT\ln$ terms).

## Thermodynamic Model & Table Conventions

### Units & Physical Constants
- Free energies $\Delta G$ and enthalpies $\Delta H$: $\mathrm{kcal/mol}$.
- Temperature $T$: $\mathrm{K}$, reference $T_0 = 310.15\,\mathrm{K}$ ($37.0\,^\circ\mathrm{C}$).
- Gas constant: $R = 8.31446261815324 / 4184.0 \approx 1.98720425864083 \times 10^{-3}\,\mathrm{kcal/(mol\,K)}$ (CODATA 2018 with thermochemical calorie $1\,\mathrm{cal} = 4.184\,\mathrm{J}$).

### Temperature Scaling
Every parameter with published $\Delta G^\circ_{37}$ and $\Delta H^\circ$ is scaled linearly assuming $\Delta C_p = 0$:
$$\Delta G(T) = \Delta H^\circ - \frac{T}{T_0}\left(\Delta H^\circ - \Delta G^\circ_{37}\right)$$
When $T = 310.15\,\mathrm{K}$, exact $\Delta G^\circ_{37}$ values are returned directly. When $|T - 310.15| > 10^{-9}\,\mathrm{K}$, a warning is emitted because the $\Delta C_p = 0$ approximation loses accuracy far from $37\,^\circ\mathrm{C}$. The loop-length extrapolations are entropic ($\Delta H$ held at the last measured size, as NNDB and Lu 2006 state), so they scale as $T/T_0$: $1.75RT\ln(\cdot)$ for hairpins and bulges, $1.08\,(T/T_0)\ln(\cdot)$ for internal loops.

### Canonical Pairs
Only canonical Watson–Crick (`AU`, `UA`, `CG`, `GC`) and wobble (`GU`, `UG`) base pairs are permitted, and every hairpin loop must contain at least $3$ unpaired nucleotides ($j - i \ge 4$).

### How the AU/GU terms are applied (published convention)
The tables hold the values **as NNDB publishes them**; nothing is pre-subtracted. The program adds:
- **Helix-end term** $+0.45$ ($\Delta H$ $+3.72$) per AU or GU pair at a helix end that closes a **hairpin loop** (including special hairpins), a **bulge of more than one nucleotide** (both closing pairs), the **exterior loop**, or a **multibranch loop** (closing pair and every branch). Not at 1-nt bulges (stacking continues, NNDB §6.1).
- **Internal loops never get the helix-end term** (NNDB §7.2: the AU/GU closure "is used instead of the AU or GU penalty at the end of the helix"). The `int11`/`int21`/`int22` values **already contain** the closure (NNDB §7.4: "these tables incorporate the AU/GU closure penalties and therefore no AU/GU helix end penalty should be applied"). Generic internal loops add the closure term $+0.7$ ($\Delta H$ $+5.0$) per AU or GU closing pair.
- **Special hairpins with an A-U closing pair** (the four hexaloops) get the helix-end term on top of the tabulated loop value. Reason: Mathews 2004 says the AU/GU terminal pair penalty "is also applied at the ends of helices closed by hairpin loops", the special-loop table lists loops whose *loop* free energy differs by 0.9 from the loop model, and Lu 2006 defines loop values as $\Delta H_{\text{stem-loop}} - \Delta H_{\text{stem}}$ with the stem computed by the helix rules (which include the terminal AU term). This is a reading of the sources, not a sentence they state for hexaloops; the old RNAstructure files instead treated the hexaloop values as already including it (see the comparison).

The old files' quirk (comment headers in `rna.int11.dg` / `rna.int22.dg` showing values 1.0 higher than their data rows, e.g. 1.9 vs 0.9 for A-U/A-U) came from RNAstructure storing these tables with $2 \times 0.5$ subtracted and adding its 0.5 helix-end term back at run time. The NNDB HTML data rows carry the full value (1.9), which is what this package stores and uses with no end term added.

### Loop Energy Components
1. **Stacks** (`helix.tsv`): $\Delta G(\text{stack } i,j \to i{+}1,j{-}1)$; the 21 unique published stacks are expanded to all 36 ordered pairs of pairs by 180° rotation.
2. **Hairpin loops** of $m = j - i - 1 \ge 3$ unpaired nucleotides (NNDB §5):
   - Special loops ($m = 3, 4, 6$; sequence including the closing pair in `hairpin.tsv`): tabulated value + helix-end term.
   - $m = 3$: initiation(3) + C3 penalty if all C + helix-end term.
   - $m \ge 4$: initiation($m$) + terminal mismatch (`terminal_mismatch.tsv`) + UU or GA first-mismatch bonus ($-0.9$ / $-5.8$; G on the 5' side, A on the 3' side; not AG) + GG first-mismatch bonus ($-0.8$ / $0.0$) + special GU closure ($-2.2$ / $-14.8$; a G-U closing pair whose G is preceded by two Gs) + all-C penalty $0.3m + 1.6$ ($\Delta H$ $3.4m + 7.6$) + helix-end term.
   - Initiation for $m > 9$: $\Delta G(9) + 1.75RT\ln(m/9)$, $\Delta H(9)$.
3. **Bulge loops** (NNDB §6):
   - $n = 1$: initiation(1) $= 3.81$ + the stack of the two closing pairs + special C bulge ($-0.9$, $\Delta H$ 0) when the bulged C is next to a paired C. The macrostate $-RT\ln(\text{states})$ term of NNDB §6.1 is not added to single structures: each shifted bulge position is its own structure in the partition function, so their Boltzmann weights already sum to that degeneracy (and MFE and partition function stay consistent).
   - $n > 1$: initiation($n$) + helix-end term on both closing pairs; $n > 6$: $\Delta G(6) + 1.75RT\ln(n/6)$, $\Delta H = 7.1$.
4. **Internal loops** (NNDB §7): 1×1, 1×2 (2×1 by 180° rotation) and 2×2 from the tables; all others: initiation($n$) ($n > 6$: $2.0 + 1.08\ln(n/6)$, $\Delta H$ $-1.3$) + $0.6\,|n_1 - n_2|$ ($\Delta H$ $3.2$) + first-mismatch term on each side (0 for 1×($n$−1) loops; 2×3 classes RA/YG, YA/RG, RG/YA, YG/RA, GG, UU where R/Y is the 5' nucleotide of the closing pair seen from the loop; "other" AG, GA, GG, UU) + closure $0.7$ per AU/GU closing pair.
5. **Multibranch loops**: $a + b\,n_{\text{unpaired}} + c\,n_{\text{helices}}$ with $a = 9.3$, $b = 0$, $c = -0.9$ ($\Delta H$ $30.0$, $0$, $-2.2$); the closing helix counts as a helix. Helix-end term at every helix end in the loop.
6. **Exterior loop**: helix-end term per helix; dangles per `dangle_mode`.
7. **Dangle modes** (applied identically in MFE and partition function, so $\Delta G_{\mathrm{ens}} \le \Delta G_{\mathrm{MFE}}$ holds exactly):
   - `"d2"` (default): both the 5' and the 3' dangling-end terms (`dangles.tsv`) apply independently at every exterior and multibranch helix end (except at the sequence ends). Note NNDB §3 treats a helix end extended on both strands as a terminal mismatch; `d2` is the common DP simplification that sums both dangles instead.
   - `"d0"`: no dangling ends; only helix-end terms.
8. **Internal and bulge loops in the recursion** are limited to $n_1 + n_2 \le 30$ unpaired nucleotides (hairpins are not limited). `structure_free_energy` scores larger loops with the same formulas.

### Comparison with the removed RNAstructure tables

After the new tables were complete, the 30 files were copied to scratch and compared programmatically (`effective` energies: old table value + the old program's run-time helix-end additions vs new table value + the new program's run-time additions). 321 differences; the grouped list, with the verdict for each:

| Family | # (ΔG / ΔH) | Old → new | Verdict and reason |
| --- | --- | --- | --- |
| Stacks | 30 / 34 | 1-decimal → 2-decimal (e.g. CG→AU −2.1 → −2.11), max 0.05 | **New**: NNDB/Xia 1998 print 2 decimals; NNDB worked examples use them. |
| AU/GU end term | 4 / 4 | 0.5 / 3.7 → 0.45 / 3.72 | **New**: NNDB table value ("Per AU end", "Per GU end"). |
| Hairpin first mismatch (effective) | 63 / 63 | −0.05 / +0.02 | Same tables; the change is the end term above. |
| Hairpin mismatch UA, 5'A/3'G | 1 ΔG | −1.0 → −1.1 | **New**: NNDB terminal-mismatch table prints −1.1. |
| Hairpin mismatch CG, 5'G/3'C | 1 ΔH | +5.6 → −5.6 | **New**: NNDB prints −5.6; Lu 2006 says pairing-capable mismatches take the A–C value, which is −5.6 for C-G. The old +5.6 looks like a sign error. |
| Hairpin mismatch UG, 5'G/3'C | 1 ΔH | −5.3 → −6.3 | **New**: NNDB prints −6.3 = the UG A–C value, as Lu 2006's rule requires. |
| Special hexaloops (effective) | 4 / 4 | +0.45 / +3.72 | **New (reasoned, see "How the AU/GU terms are applied")**; the old files assumed the value includes the end term. Flagged as the main judgement call. |
| Loop initiation, hairpin n = 10–30 | 21 ΔG | 1-decimal rows → formula, max 0.085 | **New**: NNDB formula $\Delta G(9) + 1.75RT\ln(n/9)$ evaluated exactly; old rows are the same formula rounded. |
| Loop initiation, bulge n = 1 and 7–30 | 25 ΔG | 3.8 → 3.81; rows → formula, max 0.099 | **New**: NNDB prints 3.81; formula as above. |
| Loop initiation, internal n = 7–30 | 24 ΔG | rows → formula, max 0.090 | **New**: NNDB formula $2.0 + 1.08\ln(n/6)$. |
| Internal "other" mismatches GG / UU | 12 ΔG | GG −1.0 → −1.2, UU −0.6 → −0.7 | **New = NNDB** (old = Lu 2006 Table 6); ruling 2 above. |
| Internal "other" ΔH, AU/GU-closed AG and GG | 8 ΔH | 0.1 lower | **New**: closure ΔH 5.0 applied uniformly; the old files imply 5.1 for these cells only (rounding in the old file). |
| 2×3 mismatches GG / UU | 12 ΔG | GG −0.7 → −0.8, UU −0.3 → −0.4 | **New = NNDB** (NNDB example uses −0.8; −0.3 matches no source we read). |
| 2×3 GA on A-U / G-U pairs | 2 ΔG, 2 ΔH | mismatch ΔG −1.1 → −1.2, ΔH −10.8 → −10.9 | **New**: A and G are purines, so 5'RG/3'YA ($-1.2$, $-10.9$) applies; the old ΔG used the 5'YG/3'RA value $-1.1$, the old ΔH is 0.1 off. |
| 2×3 AG on U-A / U-G pairs | 2 ΔH | 0.1 lower | **New**: 5'YA/3'RG ΔH −5.7 + 5.0. |
| Multibranch $c$ | 1 ΔG | −0.6 → −0.9 | **New**: ruling 1 (Mathews 2004 DP optimum). |
| Asymmetry cap | 1 | 3.0 → none | **New**: ruling 7. |
| Intermolecular initiation (unit tests only) | 1 / 1 | 4.1 / 3.6 → 4.09 / 3.61 | **New**: NNDB table value. |
| Dangles, 1×(n−1) mismatches, 1×1, 1×2, 2×2 (effective), triloops, tetraloops, other scalars | 0 | — | Identical (see the independence caveat above for the 1×1/1×2/2×2 tables). |

### Known-answer cases (`instrument.json`)
All 21 earlier cases were kept (same inputs); their expected values were recomputed by hand from the published numbers, and each case name now states its sum (e.g. NNDB Hairpin Example 1: $-2.11 - 2.24 - 2.11 + 0.45 - 0.8 + 5.4 = -1.41$, which NNDB prints rounded as $-1.4$). Closed-form ensemble cases (two-state triloops, the nine-state `GCCUCGGC` ensemble) were recomputed from the hand-summed state energies. Ten cases were added, one per table family (`helix`, `dangles`, `terminal_mismatch`, `hairpin`, `bulge`, `internal`, `int11`, `int21`, `int22`, `multibranch`), each with its hand sum in the name. No tolerance was changed.

### Overflow-Safe Partition Function Scaling & Cross-Machine Agreement
To avoid IEEE-754 `f64` overflow or underflow for long high-GC sequences at low temperatures (e.g. $\Delta G_{\mathrm{MFE}} = -1197.52\,\mathrm{kcal/mol}$ for `(GC)148 AAAA (GC)148`, $N = 596$, $T = 273.15\,\mathrm{K}$), every nucleotide carries a uniform scaling factor $\sigma = \exp(\min(0, \Delta G_{\mathrm{MFE}}) / (N R T))$. Every structure of length $N$ is scaled by $\sigma^N$, keeping $Q_{\mathrm{scaled}} \ge 1$ and well inside `f64` normal range, and the exact ensemble free energy is recovered as $\Delta G_{\mathrm{ens}} = N e_{\mathrm{scale}} - RT \ln Q_{\mathrm{scaled}}$.

In `instrument.json`, `agreement.near_zero` (`1e-12`) is declared on scalar readings that can sit at exact zero (`mfe_kcal_mol`, `ensemble_free_energy_kcal_mol`, `centroid_free_energy_kcal_mol`, `mea_free_energy_kcal_mol`, `ensemble_diversity`, `centroid_distance`, `mean_unpaired_probability`), and signed `-0.0` is normalized to `+0.0`, preventing cross-architecture rounding noise near zero from causing spurious replay disagreements.

### Length Cap & Release-Mode Benchmark
The sequence length cap is `MAX_SEQUENCE_LEN = 600` nucleotides (raised from 300 after release-mode benchmarking on Apple Silicon, when all tested sequences up to $N = 600$ finished in $< 2\,\mathrm{s}$).

Re-timed 2026-12-10 after the table rebuild, on the same Mac under heavy load (load average 28–42), release build, single run each:
- `(GC)123 AAAA (GC)123` ($N = 496$, $273.15\,\mathrm{K}$): $\Delta G_{\mathrm{MFE}} = -994.15\,\mathrm{kcal/mol}$, $1.4\,\mathrm{s}$.
- `(GC)148 AAAA (GC)148` ($N = 596$, $273.15\,\mathrm{K}$): $\Delta G_{\mathrm{MFE}} = -1197.52\,\mathrm{kcal/mol}$, $p_{\mathrm{MFE}} = 0.9960$, $4.1$–$7.2\,\mathrm{s}$; no overflow.
- A random $N = 600$ sequence at $310.15\,\mathrm{K}$: $3.0$–$4.8\,\mathrm{s}$.

The old and new builds were timed side by side under the same load and ran equally fast (≈ 3.0–5.0 s for both $N = 600$ sequences), so the spread is machine load, not the tables (loop-initiation terms for $n \le 30$ are precomputed at load time). All runs stay well within `timeout_s = 30`.

## Inputs, Warnings & Refusals

- **Refusals** (returned as `{"error": ..., "hint": ...}`):
  - Empty `sequence` or length $> 600$.
  - Any character outside `ACGUTacgut` (no ambiguous IUPAC bases or whitespace).
  - `temperature_k` non-finite or outside $[273.15, 373.15]\,\mathrm{K}$.
  - `dangle_mode` other than `"d2"` or `"d0"`.
  - `pair_prob_threshold` non-finite or outside $[0, 1]$.
- **Warnings** (populated in `warnings`, setting `all_ok = false`):
  - Presence of DNA thymine (`T`/`t`), which is normalized to `U`.
  - `temperature_k` differing from $310.15\,\mathrm{K}$ ($37\,^\circ\mathrm{C}$).
  - Sequence length $< 5$ (no hairpin can form).

## Limitations

1. **No pseudoknots**: Dynamic programming sums strictly over non-crossing (nested) secondary structures.
2. **Maximum internal/bulge loop size**: Internal and bulge loops during $O(N^3)$ DP are capped at $n_1 + n_2 \le 30$ unpaired nucleotides (standard Zuker/McCaskill convention; hairpin loops have no upper cap).
3. **Linear multibranch approximation & no coaxial stacking**: Uses the Mathews et al. (2004) dynamic-programming multibranch parameters (`a = 9.3, b = 0, c = -0.9`; ΔH `30.0, 0, -2.2` from Lu et al. 2006) and `"d2"`/`"d0"` dangling ends, without coaxial stacking, terminal mismatches in exterior/multibranch loops, or the NNDB average-asymmetry and strain terms.
4. **Single-nucleotide bulge state-degeneracy omission**: Omits NNDB Section 6.1's macrostate $-RT \ln(\text{number of states})$ term on individual structures (see Loop Energy Components, item 3).
5. **GGUC/CUGG tandem-GU context not applied**: the NNDB context value ($-4.12$ for three stacks) is not used; 5'GU/3'UG always takes $+1.29$ (see ruling 6).
6. **Standard buffer conditions**: Parameters correspond to $1\,\mathrm{M}\ \mathrm{NaCl}$ aqueous buffer without divalent ions ($\mathrm{Mg}^{2+}$) or modified nucleotides.
7. **Temperature extrapolation**: $\Delta G(T) = \Delta H - T\Delta S$ assumes $\Delta C_p = 0$ and uses Lu–Turner–Mathews (2006) enthalpies; accuracy degrades far from $310.15\,\mathrm{K}$.
8. **Sequence length cap**: Sequences longer than $600$ nucleotides are refused to keep $O(N^3)$ runtime well within `timeout_s = 30`.
