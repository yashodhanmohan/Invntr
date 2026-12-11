# Corroboration report — Singh et al., Nature 660, 404–410 (Invntr recipe `nature-660-rotor.json`)

Reviewer: Claude Fable 5.2, independent of the Gemini run. All numbers below were recomputed from the raw `MOESM5–8` workbooks (openpyxl + raw XML via zipfile) and raw `article.html`. Scripts: `<lab>/scripts/`.

## 1. Verdict

**Replay: Pass. Essay: Issues found, not ship-ready as published.** The arithmetic replays exactly and the physics-level findings mostly hold, but the essay has four refuted statements (the mA 'typo', 'below both cutoffs', the p-value attribution, 'of a percent'), a wrong row number, and a false '24 hours after publication' premise.

**Replay:** fresh lab, registry instruments, `--admit`: 10/10 instruments admitted, **53/53 steps agree, 0 differ, 0 failed, 0 skipped, 1,461/1,461 readings**.

Limit of that score: many steps take hand-typed numbers as inputs (`observed: [27, 0]`, `table: [[117,3],[2,92]]`, `I_meas: 37.2627`, `gamma: 0.109`, `r: -0.999`). Replay proves the arithmetic is deterministic. It does not prove the inputs were extracted correctly. The checks below do that.

## 2. Claim-by-claim

| # | Claim | Verdict | Independent result |
|---|---|---|---|
| 1a | MOESM6: all 6 Fig 2g/2h headers say `(mA)`, a 1,000× typo by Springer/authors | **REFUTED as worded** | One shared string, used in 6 cells (Fig2g B3/E3/I3, Fig2h A3/D3/G3). Its runs are `"Current onset, " / I / onset / " (" / "m" in font **Symbol** / "A)"`. A Latin `m` in Symbol font displays as **μ**. Rendered with the Symbol font the header reads `(μA)` (inferred from the font run; I did not render it; a viewer lacking Symbol would show `m`). There is no typo in the file. It is a text-extraction trap: openpyxl/pandas drop the font and return `mA`. |
| 1b | Values are μA-scale; 321 junctions; F = 456.82, p = 3.16e-94, η² = 0.742 | CORROBORATED | Fig 2g values 0.38–5.00; 144 + 107 + 70 = 321; F = 456.818, p = 3.157e-94, η² = 0.7418 (on bin-centre-expanded histogram data, not raw junction values). Article text gives no unit for I_onset; μA is inferred from Fig 1c (onset ≈ 0.7–1 μA) and the ~50 μA expulsion limit. |
| 1c | "Fivefold" 3.04 → 0.62 μA | NUANCED | 3.040 / 0.620 = 4.90× is compressed vs intermediate only. Over-stretched mean is 1.554 μA, i.e. 2.51×. Parabola minima 3.42 / 3.32 / 3.67 Å confirmed; raw minima are at 3.6 / 2.8 / 3.5 Å. DFT grid is 1 Å (0, 0.9, 1.9, 2.9, 3.9…), and at 0.5 V the DFT peak is at 1.9 Å, so "0.4–0.8 Å past the 2.9 Å peak" is not resolvable. |
| 2 | MOESM5 Fig1f: row 11,490 reads 5.75616 between 5.7435 and 5.7445 | **NUANCED (row number wrong)** | The bad cell is **A11491** (raw XML: A11490 = 5.7435, A11491 = 5.75616, A11492 = 5.7445). Row 1 is blank, row 2 is the header. Only irregular step in any of the six traces. Step = 12.66 ms, i.e. +12.16 ms over nominal. Should be 5.7440. |
| 3 | Fig 1c: 37.26 μA / 0.594 G₀ at 0.810 V, 90.83 μA / 1.45 G₀ at 0.811 V, 30.80× vs cubic | CORROBORATED numerically, **NUANCED in meaning** | 37.2627 μA, 0.5937 G₀; 90.8304 μA, 1.4455 G₀. Ratio 30.80× vs our fit (V ≤ 0.66 V), 30.05× vs the authors' blue curve (1.2402 μA), 8.95× vs the previous sample (4.164 μA at 0.809 V, already 3.45× above cubic). The 0.810 V point is **one sample** on a monotonic runaway: 4.16 → 37 → 91 → 151 → … → 4,980 μA (78 G₀) in 15 mV. "Plateau" is wrong; it cannot be told apart from a mid-collapse sample. The fit ratio also moves with fit window: 21.5× (≤0.1 V), 40.7× (≤0.2 V), 30.7× (≤0.6 V). |
| 4a | 27/27 at +420 mV (2.70 Hz), 15/15 at −420 mV | CORROBORATED | Own state assignment (A high, B mid, C low; ≥2-sample debounce): 27 ABCA / 0, 15 ACBA / 0. Without debounce, slew samples give 26/2 and 14/2. ±540 mV: 90/3 and 77/2. |
| 4b | p = 2.63e-43 "at ±420 mV" | **REFUTED attribution** | That p is the pooled ±420 **and** ±540 table [[117,3],[2,92]]. ±420 alone, [[27,0],[0,15]]: Fisher p = 1.0e-11. |
| 4c | ~89 % / ~68 % of cycles miss state C at ±660 mV | NUANCED | +660: 88.7 % (86.8–88.9 % over threshold choices). −660: 64.8 % (64–70 %). With a 2-sample debounce: 95 % / 98 %. C dwell is 0.5–0.7 ms, i.e. one sample, not "roughly 1 ms". Resolved C visits, my count: +660 B→C→A 27 vs A→C→B 0; −660 A→C→B 96 vs B→C→A 3, Fisher p = 1.7e-24. Polarity reversal holds, but the essay's p = 6.86e-73 comes from a hand-typed table [[108,8],[12,296]] that I could **not reproduce**. Also 32 of 59 (+660) and 60 of 159 (−660) caught C visits are B→C→B and carry no direction. The authors already disclose this in SI §2.3 / Fig. S8 ("state C … represented only occasionally by 1–3 data points", "finite experimental sampling rate"). Not our discovery. |
| 4d | 1.18 × 10¹² electrons per 360° turn | CORROBORATED | I = 0.16961 μA (trace mean), f = 27 jumps / 10 s / 3 = 0.90 Hz; I/(e·f) = 1.176e12. P = 0.42 V × 0.1696 μA = 71.2 nW. Recipe's own uncertainty is ±0.40e12 (34 %); essay omits it. |
| 4e | η = 5.56 × 10⁻¹³, "half a trillionth of a percent" | **NUANCED number, REFUTED wording** | η = 6γ·e·f / I with **γ = 0.109**. That γ is the 20 K-assumed value for Sets 3/4, different junctions measured at 0.48–0.77 V, and the largest in Table S2. At 4.2 K, γ = 1.15–2.3 % gives η = 0.6–1.2e-13. Honest range ≈ 6e-14 to 6e-13. It is torque work over Joule heat, and with no load all of it is dissipated by friction, so it is not a thermodynamic efficiency. 5.56e-13 is half a trillionth as a fraction, i.e. **5.6e-11 percent**. "Of a percent" is off by 100×. |
| 5a | Fig 3c 92 + 37 = 129, Fig 3d 92 + 38 = 130 | CORROBORATED | Exact. The unpaired cell is Fig3d C41 = 0.80663 G₀. |
| 5b | "Two atomic contacts formed below **both** cutoffs (45, 50 μA and 0.724, 0.745 G₀)" | **REFUTED** | Row-paired (implied V = I/G come out round: 0.82, 0.94, 0.98, 1.20 V…), they are **four different junctions**: 45 μA ↔ 0.986 G₀, 50 μA ↔ 0.787 G₀, 0.72432 G₀ ↔ 55 μA, 0.74458 G₀ ↔ 65 μA. None is below both. |
| 5c | 42 of 92 (45.7 %) molecular junctions in [0.724, 0.780] G₀ | NUANCED | 41 in [0.724, 0.780]; 42 only if the 0.78015 G₀ maximum is included. Also: the paper only claims molecules stay ≤ 0.78 G₀, not that atomic contacts sit above it; only the 52 μA wording is contradicted by data. Welch t = 15.48, p = 1.17e-21 and t = 8.96, p = 8.96e-12 confirmed. |
| 6a | Fig 4a: 3.12× at E = 0, 1,722× at −0.18 eV | CORROBORATED, NUANCED | 3.118× and 1,721.9× (max/min over 36 angle slices). The 1,722× is a single 0.01 eV grid point on a sharp resonance (T = 1.17): 222× at −0.17, 1,393× at −0.19, 1,202× at −0.20. Angle-averaged/min is 318×. New oddity: the deposited `Angle (Radian)` column is rounded to whole radians (0,0,0,1,1,…6) for 36 slices; the pattern matches round(10° × k), so the grid is 10°. Model 16.81× at 0.998 V confirmed. |
| 6b | Set-4 V₀ = 1.050 ± 0.025 V vs Table S2 1.1 ± 0.1 V | CORROBORATED | a = −43.504 ± 3.480, b = 63.345 ± 4.797, exact r = −0.99922, V₀ = 1.0503 ± 0.0247 V (1σ; 95 % = ±0.057). Uncorrelated propagation gives ±0.097, matching the table. ±0.025 is 1σ; say so. |

## 3. Corrections to `site/papers.py` (`paper2_essay_page`) and `site/data/papers/nature-660-rotor.json`

Must fix:

1. **Publication date and "24 hours".** `article.html` metadata: published online **22 October 2026**, version of record 2 December, issue date 10 December 2026. "8 December 2026" appears nowhere. "Within 24 hours of publication", "24 hours after release", and the subtitle are false: the audit ran at least 7 days after the version of record and 7 weeks after online publication. Fix `published`, the drop-cap paragraph, the subtitle, and the takeaway.
2. **The "1,000× Excel unit trap" (§4 heading, body, takeaway, r0120 title).** Rewrite. The workbook displays μA correctly; the `m` is in Symbol font. Honest version: "machine readers that drop font information read `(mA)`; any automated pipeline will be 1,000× off." Remove "typo", "glitch", "mislabels", and "fixing a 1,000× mA/μA Source Data unit glitch". Nothing needs fixing at Springer.
3. **Row 11,490 → row 11,491** (cell `A11491`), in §2, the takeaway, and r0103.
4. **Fig 3 overlap bullet.** Replace "Two collapsed atomic contacts actually formed below both cutoffs" with: two atomic contacts halted below 52 μA (45, 50 μA) and two *other* atomic contacts have G_max below 0.78 G₀ (0.724, 0.745 G₀); none is below both. Change "42 of 92" to "41 of 92 (44.6 %)" or widen the window to 0.7802.
5. **p = 2.63 × 10⁻⁴³** is pooled ±420 and ±540 mV. Either say so or quote Fisher p = 1.0 × 10⁻¹¹ for ±420 mV.
6. **"half a trillionth of a percent"** → "about half a trillionth". Also state the assumption (γ = 10.9 % at an assumed 20 K, from other junctions) and give the range 0.6–5.6 × 10⁻¹³. Call it "torque work per unit Joule heat", not efficiency of an engine doing work.

Should tighten:

7. **"30.80× conductance jump" and subtitle "conduct 30× better".** It is one sample in one junction, on a runaway. Say "a single 0.810 V sample at 37 μA, 30× the cubic baseline and 9× the previous point, before the junction fails". Drop "plateau". Drop the two decimals. Note the smooth pre-jump enhancement is 3.4×.
8. **"fivefold"** → "about fivefold versus compressed, 2.5-fold versus over-stretched"; note means come from histogram bins.
9. **Sampling-rate section.** Credit SI §2.3 / Fig. S8, which already states state C is lost to finite sampling at 660 mV. Our contribution is the count. "~89 %" and "~68 %" depend on accepting single-sample visits; give ranges (87–89 %, 64–70 %). "2 kHz digitizer" → "2 kHz deposited traces" (the SI quotes a 100–200 kHz DAQ rate elsewhere). "roughly 1 ms" → "about one 0.5 ms sample".
10. **"full 120,000-sample current traces"** → six traces of 20,000 samples (10 s each).
11. **"barriers of roughly 420 meV"** is the DFT hollow–hollow value. The fitted experimental barriers are 12–24 meV (4.2 K) or 55–115 meV (20 K). Say "DFT" and state the gap.
12. **"0.4–0.8 Å past DFT's 2.9 Å torque peak"**: delete or soften. The DFT grid is 1 Å and the peak moves to 1.9 Å at 0.5 V.
13. **1,722×**: say "peak-to-valley at one 10 meV grid point on the HOMO resonance"; neighbours are 222× and 1,393×.
14. **"while collapsed atomic contacts sit above"** attributes to the paper a conductance claim it does not make.
15. **Small:** "Au(111) tips" (Au(111) is the DFT model; the experiment is a break junction); "never rotates" (paper: no cyclic jumps or shoot-up observed); "exactly 2.70 Hz" is a jump rate, 27 jumps in 10 s, while rotation is 0.90 Hz; "100 % polarity-reversible directionality" holds for ±420 mV traces, raw counts at ±540 mV show 3/93 and 2/79 reverse-labelled jumps; "V₀ ± 0.025" is 1σ; colophon "1,461/1,461 exact" should say it verifies recomputation, not extraction.
16. **Same errors live outside the essay body:** `papers.py:370` (index card: "1,000× unit typo & row-11490 glitch"), `papers.py:739` and `:807` (Fig 2g SVG docstring and "fivefold" caption), receipts r0100, r0103, r0120 in the data JSON, and the recipe's own plot title ("corrected from MOESM6 mA typo"), which needs a recipe re-export.
17. **"roughly 10⁻²³" backward hopping** is the paper's own figure (SI §2.4.1, using dataset 3's slope of 63 V⁻¹). Attribute it to the authors; other sets give 2e-12 to 7e-16.
18. **Q₁₀ = 1.35 × 10⁴** comes from a recipe step fed synthetic rate constants at 15–42 K, not measurements. Label it as an illustration or cut it.
19. **Worth adding:** the rounded `Angle (Radian)` column in MOESM8 Fig4a is a genuine deposit defect, unlike the μA header.

## 4. Scope

Also confirmed from raw data: HH/TT DFT barrier 424.3 vs 3.98 meV = 106.6×; our cubic baseline vs the authors' blue curve at 0.81 V = −2.45 %; Table S2 refit values match (Eb/kT 32.10, 37.15, 55.12, 66.53, 48.47).

Not independently checked: the 0.94 Hz and 37.3 Hz spectral corner frequencies, the Hückel 2.09 eV gap, the 80 selftests, the 10/10 claims, the "35 cells within 4.52 %" maximum, and the Figure 2 image axis label (images were not available locally).
