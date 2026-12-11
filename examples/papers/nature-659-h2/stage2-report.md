# Corroboration report: Huang et al., Nature 659, 357–364 (Invntr paper #1)

Reviewer: Claude Fable 5.2, independent of the Gemini run. Lab: `<lab>`.
Scripts and raw output: `<lab>/audit/` (`a1_fig1.py` … `a6.out`).

## 1. Verdict

**Pass with corrections.** The paper's core discovery survives. Three things in our essay do not.

- **Replay:** 50/50 steps agree, 1,174 readings checked, 0 differ, 0 failed, 0 skipped (`replay.log`).
- **Version drift:** 5 steps ran on newer instruments than the recipe names (fit 0.3.0→0.3.1 ×2, plot 0.2.1→0.2.2 ×3). Readings still agree.
- **Provenance:** all 17 raw files I checked are byte-identical to the authors' GitHub clone (commit `ebb68ac`). All five `_clean.csv` files match their raw parents with zero difference (the two proxigram ones only drop empty bins). The `fig1_nn1` and `fig3_z` series the essay plots match the raw files to rounding. Every `ion% × count` gives an integer.
- **Limit of the replay:** the count tables in the recipe are typed-in literals. The replay proves the arithmetic is repeatable, not that the counts are right. I re-derived every count from the raw CSVs. They are right.

## 2. Claim-by-claim

| # | Claim | Verdict | My numbers |
|---|---|---|---|
| 1a | Paper says NN1 "approximately 0.8 nm" | CORROBORATED | Quote is at line 57 of `paper_text.txt`, verbatim. |
| 1b | CSV peaks 0.575 (obs) / 0.625 (rand) | NUANCED | Argmax is right, but the split is noise: the randomized curve has 42,572 at 0.625 and 42,526 at 0.575, a gap of 46 counts against √N ≈ 206. Parabolic modes are 0.589 and 0.602. Both are "about 0.6 nm". |
| 1c | Poisson formula `(2π·n)^(-1/3)` | CORROBORATED | Exact. From w(r) ∝ r²·exp(−4πnr³/3), mode at r³ = 1/(2πn). General k: r³ = (3k−1)/(4πn). |
| 1d | "Physics predicts 0.634 nm" confirms the CSV | NUANCED | η = 0.50 is a free choice. A direct Poisson fit to the CSV gives n = 0.72 nm⁻³, i.e. η ≈ 0.58. Worse: the replicate tip (ED1) has the same 1.445 at.% D but peaks at 0.425 nm, which needs η = 1.6. Impossible. Reconstruction volume differs between tips, so the model cannot "confirm" anything. |
| 1e | (mine) η-free test | — | Poisson NN5/NN1 mode ratio is 7^(1/3) = 1.913. CSV: 1.92–1.96. Paper text: 1.2/0.8 = 1.50. The paper's NN5 figure (1.2 nm) matches the CSV (1.125–1.175). Only the NN1 figure is wrong. This is the clean proof. |
| 2 | Bulk D 1.443 % raw, 1.610 % corrected, paper 1.3 % / 473 wt ppm | CORROBORATED, interpretation NUANCED | 510,975 / 35,404,310 = 1.4433 %. Corrected 504,966 / 31,355,624 = 1.6104 %. 1.3 at.% → 472.8 wt ppm; 473 back-converts to 1.3005 at.%. 1.443 % → 525.0; 1.610 % → 589.2 (essay: 588.6, different mean mass). The corrected value is higher only because 4.05 M background ions (11.4 %, mostly Ni) leave the denominator. The D count itself falls. |
| 3a | 144/107,855 vs 1/33,399 = 44.6× | CORROBORATED, NUANCED | Bins z ≥ 8.0 nm (25 bins) and z ≤ 3.5 nm (8 bins). Ratio 44.59. Fisher exact p = 7.9×10⁻¹⁶ (Yates χ² = 41.10, p = 1.45×10⁻¹⁰ reproduces). Exact 95 % CI on the ratio: **[7.9, 1,773]**. Move the matrix edge one bin (z ≤ 4.0) and it is 17×. The whole-tip 2 Da background (12.25 of 722,525 ions, `fig3_bulk.csv`) predicts 0.57 background counts in the matrix window, so the single matrix ion is consistent with zero. |
| 3b | 1 Da control flat, p = 0.715 | CORROBORATED for Fig. 3 only | Welch t = −0.372, p = 0.715. Pooled: 74/107,855 vs 27/33,399, ratio 0.85, Fisher p = 0.48. But in the replicate (ED4) 1 Da H is **depleted** in L1₂: 0.60×, p ≈ 10⁻⁵⁸. In Inconel L1₂ it is **enriched** 1.29× (p = 0.013) and 1.64× (p = 10⁻⁷). "Flat" is one tip. |
| 3c-i | Ni z₀ = 5.55, D z₀ = 7.76 (the fit) | CORROBORATED | Unweighted fit reproduces exactly: Ni 5.553 ± 0.055, D 7.763 ± 0.416, from 14 of 15 start points. Al, Ti, Co, Cr all put the boundary at 5.44–5.62. |
| 3c-ii | "+2.21 nm lag" as a physical number | NUANCED | The D fit returns w = 0.38 ± 0.60 nm (undetermined) and baseline c0 = 0.022 %, seven times the measured matrix. Three tests, three answers. (1) Simulating D that follows the Ni shape exactly, the same fit lands at z₀ ≥ 7.76 in 0.4 % of 2,000 draws (p = 0.004); bootstrap lag CI [1.7, 3.5] nm. (2) Fit-free: zone 5.5–7.5 nm has 10 D ions against 20.2 expected (p ≈ 0.01, window chosen after the fact). (3) Poisson-likelihood fit on the counts: z₀ = 6.42, 95 % CI [5.15, 7.65], lag +0.87 nm, test against the Ni position p = 0.17. Baseline pinned to the matrix: 6.77 ± 0.73. So a lag probably exists; its size is 0.9 to 2.2 nm depending on the estimator. One line profile, one precipitate. |
| 3c-iii | "Deuterium doesn't rise until 7.76 nm" | **REFUTED** | Raw file: 16 D ions between 4.0 and 7.5 nm (2,2,2,1,3,2,2,2) against 1 ion in the eight matrix bins. D is at 0.038 % by 4–5.5 nm, 13× matrix. It starts rising with Ni at 4 nm. |
| 4a | 7.41×, 3.06×, 2.08× | CORROBORATED, NUANCED | Counts reproduce (76/82,843; 162/1,307,972; 45/102,060; 198/1,375,138). But the bins are core d ≥ +0.5 nm against matrix d < −1.0 nm, with the 1.5 nm in between thrown away. Nobody says so. Plain inside/outside (d > 0 vs d < 0): L1₂ 5.34×, D0₂₂ 2.79×, L1₂/D0₂₂ 1.75×. |
| 4b | D0₂₂ ≈ 3× over matrix, both tips | CORROBORATED | Every threshold from 0 to 2.0 nm, both tips, both matrix definitions: 2.4× to 4.1×. Fisher p < 10⁻⁸ at d ≥ 0.5. Second tip 2.90× (62/266,927 vs 321/4,010,129). Past 2.5 nm the second tip drops to matrix level (1/13,028, then 0/4,365), but the interval there is [0.02, 4.7], so it decides nothing. |
| 4c | Deep core 2.77× and 2.40× | CORROBORATED, p-values soft | 13/32,578 vs 198/1,375,138 = 2.77×, exact CI [1.45, 4.85], Fisher p = 0.0014 (essay quotes Yates 4.87×10⁻⁴, wrong test for 13 counts). 22/22,990 vs 13/32,578 = 2.40×, CI [1.16, 5.18], Fisher p = 0.015. |
| 4d | Alternative explanations for D0₂₂ | Tested, claim survives | **H₂⁺ artifact:** 1 Da H in D0₂₂ vs matrix is 0.91× (p = 0.40) and 1.18× (p = 0.05). Not enriched. **L1₂ bleed:** deep-core D0₂₂ carries Al = 1.16 % against 0.39 % matrix and 10.0 % L1₂, so about 8 % L1₂ admixture. That explains 21–23 % of the deep-core excess (42–45 % at d ≥ 0.5). Residual still significant: 13 observed vs 5.6 expected (p = 0.005); second tip 20 vs 7.1 (p = 5×10⁻⁵). **Bins:** see 4a. Not excluded: phase-dependent H₂⁺/H⁺ ratio and ion-trajectory overlap in particles only ~3 nm deep. |
| 5 | RRNG widths 0.248 / 0.088 / 0.074 Da; R = 1,300 / 2,703 | CORROBORATED | Windows 1.976–2.224, 1.951–2.039, 1.997–2.071. Δm = 1.548 mDa; R = 1,301 (FWHM), 2,704 (10 % valley, equal Gaussians). Widths are 48×–160× Δm. Both ions sit inside all three windows. |
| 6 | Density 8.155 vs 8.58 g/cm³ | NUANCED | M = 55.394 g/mol and a = 3.56 Å give 8.155. The paper states no lattice parameter; 3.56 Å is our assumption (3.55 → 8.22, 3.57 → 8.09). 8.58 would need a = 3.500 Å, which is not this alloy. Effect on positron depth: 5 %. Nothing rides on it. |
| 7 | 83.15 K and 298 K diffusion | Arithmetic CORROBORATED, physics NUANCED | 83.15 K: D = 2.59×10⁻³⁵ m²/s, 2√(Dt) = 6.10×10⁻¹⁶ m in 1 h. 298 K: D = 6.27×10⁻¹⁵, 99 % loss from a 100 nm slab in 0.710 s. Q sweep: 10 % retained needs Q ≥ 54 kJ/mol at 10 s. All reproduce. But it is a slab with a perfect-sink surface and one D₀; a cylinder empties in 0.29 s. And Q = 45 kJ/mol is not "typical pure nickel": the standard Ni–H value is about 40.5 kJ/mol (D₀ 6.9×10⁻⁷), which gives 0.08 s. That Ni value is from my memory, not a lookup. Check it. |

## 3. Corrections to `site/papers.py` (`paper1_essay_page`) and its data file

Ranked. First three are wrong on the page today.

### Must fix

1. **The 2.21 nm "kinetic shadow" (section 3 heading, body, Fig. 3 caption, takeaway).**
   - "Deuterium doesn't rise until z₀ = 7.76 nm" is false against the raw file. There are 16 D ions between 4.0 and 7.5 nm, against 1 in the eight matrix bins. D starts rising at 4 nm, with Ni.
   - "an exact kinetic fingerprint of outer-shell outgassing" is a story hung on an unweighted fit to 2–12 counts per bin. The lag is probably real (p = 0.004 and 0.01 on two tests, 0.17 on the third). Its size is not 2.21 nm; it is somewhere between 0.9 and 2.2.
   - Replace with: "D rises with Ni but more slowly: the 5.5–7.5 nm zone holds about half the D its Ni content predicts (10 ions vs ~20). That fits a lag of roughly 1–2 nm, consistent with the rim losing D during the 10 s hold. One line profile through one precipitate." Drop "2.21 nm" from the heading and the takeaway.

2. **Four receipt chips point at the wrong computation** (`site/data/papers/nature-659-h2.json`). Right IDs are from the original lab journal.
   - "0.61 femtometres" cites `r0140`. That payload is the 298.15 K, 90 s charging run (depth 1.5 µm). The 83.15 K run is `r0144`. The titles are swapped; the payloads are not.
   - "0.71 seconds" cites `r0144` and `r0160`. Neither holds it. It is `r0141` (100 nm slab, 298 K), which is not on the page.
   - "8.155 g/cm³" cites `r0155`. That payload is an XRD pattern for L1₂ at a = 3.57 Å; the number is not in it. The density run is `r0151` (a = 3.56 Å), also not on the page.
   - "7 in L1₂ and 1 in D0₂₂" cites `r0134`, which tests L1₂ vs matrix (7/4,027 vs 3/15,091). The sentence is true to the raw file (7 / 1 / 3 across L1₂ / D0₂₂ / matrix), but the receipt tests something else. Actual L1₂ vs D0₂₂: 7/4,027 vs 1/3,815, Fisher p = 0.07.
   - Checked and correct: `r0114`–`r0127`, `r0129`–`r0133`, `r0135`–`r0137`, `r0183`, `r0184`. (`r0133`'s takeaway says χ² = 63.03; its own output says 63.08.)
   - A page whose pitch is "click any chip to inspect the exact run" cannot have this.

3. **`r0128` is marked VERIFIED and is broken.** It models the single matrix ion as a Gaussian 1 ± 1. Monte Carlo interval: [−400, +461]. Its own self-check says `mc_agrees: false`. Remove the chip, or replace with the exact interval: 44.6×, 95 % CI [7.9, 1,773].

### Should fix

4. **44.6× needs its caveat in the sentence.** It rests on one matrix ion. Say "at least ~8×, best estimate 45×". And "a second independent needle reproduces the pattern cleanly at 4.36×" is a tenfold smaller number from a different method (proxigram, not line profile). Say "reproduces the direction".

5. **"shows zero preference" for 1 Da H.** True in Fig. 3. In the replicate tip H is depleted in L1₂ (0.60×); in Inconel L1₂ it is enriched (1.3–1.6×). Say "in this profile". The useful statement is that D does not track H, not that H is flat.

6. **Inconel ratios hide their bins.** State: "core = more than 0.5 nm inside the isosurface; matrix = more than 1.0 nm outside". The figure label "WHOLE-PHASE PROXIGRAM COUNTS" is wrong; whole-phase counts give 5.34× and 2.79×. Quote ranges: L1₂/matrix 5.3–7.4×, D0₂₂/matrix 2.4–3.5×, L1₂/D0₂₂ 1.75–2.8×.

7. **"rules out interface bleed"** → "bleed explains about a fifth of it". Deep-core p-values should be Fisher exact: 0.0014 and 0.015.

8. **"The real physics is a clean three-tier solubility ladder" / "that alloy designers can actually model".** These are counts after a timed room-temperature leak. The paper itself says the distribution "can reflect both thermodynamic and kinetic effects". Call it a retention ranking.

9. **Fairness to the authors on D0₂₂.** The essay quotes only the caption ("the lack of D"). The main text (line 106) says "only a low D concentration in the D0₂₂ precipitates". Quote both. The caption is sloppy; the paper is not claiming empty.

10. **0.8 nm.** Keep the finding, fix the argument.
    - "0.575 (observed) and 0.625 (randomized)" → "both about 0.6 nm". The 0.05 nm split is one bin of noise.
    - "+39.1 %" is 0.8/0.575; against 0.6 it is +33 %.
    - Replace "Which one obeys physics?" and the η = 0.50 model with the ratio test: paper 1.2/0.8 = 1.5, Poisson 1.91, CSV 1.93.
    - "almost certainly a manuscript typo" → "the text disagrees with the deposited data". We do not know why.

11. **"likely reflecting an unannotated interior sub-volume"** is invented. Delete. Say the 1.3 at.% figure cannot be reproduced from the deposited Top Level ROI file, and explain that the corrected figure rises because background ions leave the denominator.

12. **Mass-overlap box.** "Behind the curtain" and "airtight" both overreach. The authors state the overlap themselves (Methods, line 136) and treat it as a systematic uncertainty. Say that. Also: a ranging window width is not the instrument's resolving power; the "48×–160× broader" line implies it is.

### Minor

13. **Order of events.** Tips were FIB-sharpened before charging. The cryo-PFIB step afterwards removes ice and refines the tip. The essay says they were "sharpened into ~100 nm needles" after the plunge; "100 nm" appears nowhere in the paper.
14. **1.6 V − 1.229 V = +0.371 V** uses light water. For D₂O the reversible voltage is about 1.262 V, so +0.34 V (my recall of ΔG°f(D₂O) = −243.4 kJ/mol; look it up before printing). And 1.6 V is a two-electrode cell voltage; "high cathodic deuterium fugacity" does not follow from it.
15. **Cohen's d = 2.69** is the average-variance form. Pooled-SD d is 2.17. Name the formula or drop it.
16. **"smaller than an atomic nucleus"** is classical Arrhenius extrapolated to 83 K with nickel parameters. Fine as colour; add "classically".
17. **"trying the exact same 10-second transfer on pure BCC iron would yield an empty needle"** has no run behind it. Delete or compute it.
18. **"The experiment only works because multi-element alloys inherently slow hydrogen down."** Inconel 718 is not a multi-element alloy and it worked there. The sweep is a toy slab model; say "in this model".
19. **Density.** Add "assuming a = 3.56 Å".
20. **Colophon.** "13/13 claims holding" sits next to one sentence that is false (item 1) and four chips that point nowhere useful (item 2). Recount after fixes.
21. **Headline register.** The subtitle says "to photograph dissolved hydrogen atoms for the first time"; the body says "finally catches those lone atoms" and "deuterium really is sitting in random solid solution". The paper is titled "Towards observing…" and concedes at line 108 that vacancy and elastic-field contributions "cannot be fully excluded". Our own NN1 and NN5 receipts are marked CAVEAT (NN5 w = 0.114, and χ² rejects exact randomness). Match the authors' hedge: "consistent with random solid solution".
