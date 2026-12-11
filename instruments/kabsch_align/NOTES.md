# `kabsch_align`: least-squares superposition of two protein structures

The instrument pairs the CA atoms of two structures and finds the proper rotation and translation
that minimise the sum of squared distances between pairs (Kabsch's problem). It solves it in closed
form with Horn's quaternion method: the rotation comes from the eigenvector of the largest
eigenvalue of Horn's symmetric 4×4 matrix built from the cross-covariance of the centred sets.

## What it is not

It is **not TM-align and not the TM-score program.** Those search for the superposition that
maximises the TM-score. This instrument reports the TM-score and GDT-TS of the **one**
RMSD-optimal superposition, under the names `tm_score_at_rmsd_fit` and `gdt_ts_at_rmsd_fit`. They
are lower bounds of the real scores. For the real TM-score and GDT, use `tm_score`, which searches.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

Issue #6 found the following problems in 0.1.2:

- **`tm_score` and `gdt_ts` are gone.** They were computed on the RMSD-best superposition, not
  maximised, and normalised by the number of **paired** residues. That overstates both when
  residues are missing. Use `tm_score_at_rmsd_fit` and `gdt_ts_at_rmsd_fit`, which are normalised
  by the **reference** length $L$ ($d_0$ from $L$, as `tm_score` does). On ABL1 1IEP vs 3IK3,
  chain A, 0.1.2 printed TM 0.9801 and GDT-TS 0.9566. 0.2.0 prints 0.9484 and 0.9252 (265 of 274
  residues paired).
- **Pairing.**
  - 0.1.2 keyed residues by number alone. Insertion codes (52, 52A) collided, and so did residues
    with the same number in different chains or models. In each case the wrong atoms were paired
    without notice.
  - It also fell back to pairing by file order, without saying so, when fewer than 3 numbers
    matched.
  - 0.2.0 pairs by number **and** insertion code. It refuses a structure with CA atoms in more
    than one chain unless `chain` is given, and refuses a residue that appears twice (several
    models).
  - When fewer than 3 residues pair, it refuses and points to `pair_by: "order"`, which you must
    now ask for.
- **New readings:**
  - `rmsd_if_reflected_A` and `mirror_image_suspected`: the RMSD the mirror image of the mobile
    set would give.
  - `rotation_unique`.
  - `reference_residues`, `mobile_residues`, `d0_A`, `warnings`.
- **Unchanged:** `rmsd_A`, `rotation`, `translation_A` and `aligned_residues` for single-chain
  inputs with no insertion codes. On 1IEP/3IK3 the RMSD and the paired count are identical to
  0.1.2 (0.986113 Å, 265).

The outputs changed meaning, so this is a minor bump: 0.1.2 → 0.2.0.

## Version 0.2.1 (11 December 2026): two known answers at the edge of `rotation_unique` (issue #5)

The program is unchanged; only the manifest (two cases) and these notes changed.

**Where the flag's edge lies.** Take a centred point set with scatter eigenvalues
$s_1 \ge s_2 \ge s_3$ and superpose it on a rotated copy. The cross-covariance is the scatter
matrix times a rotation, so Horn's matrix has the eigenvalues
$\pm s_1 \pm s_2 \pm s_3$ with an even number of minus signs: the two largest are
$s_1 + s_2 + s_3$ and $s_1 - s_2 - s_3$, a gap of $2(s_2 + s_3)$. The spread the program compares
it with is $\sum |p_i|^2 + \sum |q_i|^2 = 2(s_1 + s_2 + s_3)$. So the flag
`lambda[0] - lambda[1] > 1e-9 * spread` is true exactly when

$$\frac{s_2 + s_3}{s_1 + s_2 + s_3} > 10^{-9}.$$

This was read from `horn_superpose` and the flag line in `bench-kabsch-align.rs`, and checked
with numpy on the two point sets below (gap $4.000000 \times 10^{-2}$ and $3.999998 \times 10^{-4}$
against a threshold of $4 \times 10^{-3}$). It holds for a rotated copy; when the two sets differ,
the eigenvalues are those of the cross-covariance, not of one scatter matrix.

**The two cases.** Four points (0, 0, 0), (2000, 0, 0), (1000, ±d, 0), against their copy turned
90° about z and shifted by (10, 20, 30). The scatter eigenvalues are $2 \times 10^6$, $2d^2$ and 0.
With $d = 0.1$ Å the ratio is $1.0 \times 10^{-8}$ (flag true); with $d = 0.01$ Å it is
$1.0 \times 10^{-10}$ (flag false). A ratio near $10^{-8}$ needs a sideways offset near $10^{-4}$
of the length, which is why the set is 2000 Å long: PDB coordinates have 3 decimals. The mobile
y coordinates (1020.000, 2020.000) fill their 8 columns, so the x and y fields touch in the text;
that is valid fixed-column PDB.

Both cases pass on the program as it is (0.2.0 and 0.2.1 are the same binary), RMSD
$2.2 \times 10^{-13}$ Å against a tolerance of $10^{-6}$ fixed before the run. In the false case
the rotation is in fact unique mathematically; the flag calls it not unique because its gap is
below the program's $10^{-9}$ threshold, where rounding could pick the wrong roll about the line.

## Edge cases a second witness should check

- **Improper rotations (reflections).**
  - Horn's method returns a proper rotation by construction (a unit quaternion), so the
    determinant is always +1. The SVD form of Kabsch's method needs a sign correction for this;
    this method does not.
  - So a mirror-image input is never "fitted" by a reflection. Its best proper-rotation RMSD is
    reported, and that is the right answer to the question asked.
  - The instrument also fits the mirror image ($x \to -x$) of the mobile set. When that fits much
    better, it sets `mirror_image_suspected` and says so in `warnings`. The test is: reflected RMSD
    below half the proper RMSD, and at least 0.05 Å better. The thresholds are a flag and come
    from no reference.
  - Planar sets are reached by a 180° turn, so they do not raise the flag (known answer 4).
- **Degenerate and collinear sets.**
  - When Horn's two largest eigenvalues coincide (within $10^{-9}$ of the summed spread), more
    than one rotation fits best. Collinear points are one case. `rotation_unique` is then false:
    the RMSD is still exact, but the rotation is one of many. For a rotated copy the edge is
    $(s_2+s_3)/(s_1+s_2+s_3) = 10^{-9}$ (see version 0.2.1; known answers 7 and 8 sit a factor of
    10 either side).
  - A structure whose paired atoms all sit at one point (zero spread) is refused, checked for
    each structure on its own (checked by a direct run).
  - The eigen-iteration now stops on a tolerance relative to the matrix and fails if it does not
    converge. Before, it used a fixed absolute $10^{-15}$ and a cap of 80 rotations, with no check.
  - The original `linalg::kabsch` and `jacobi_4x4` are left untouched, because `tm_score` uses them
    and its replays depend on their exact bits.

## Known answers (8 cases)

They were registered before the new code ran. Each was first run against the 0.1.2 binary: cases
1–5 failed there only on readings 0.1.2 did not have, and case 6 failed on its RMSD (1.368 Å, the
insertion-code collision). Expected values come from closed forms, computed by a separate script
with no use of this program.

1. **Rigid 90° rotation and translation:** RMSD 0, TM-score and GDT-TS at the fit 1. Kept from
   0.1.2.
2. **Scaled and rotated copy.**
   - The mobile set is the reference scaled by 1.1 about its centroid, turned +90° about z and
     translated.
   - The best proper rotation is the inverse turn, $R_z(-90^\circ)$, whatever the scale. For
     $s > 0$, $\mathrm{tr}(R\,\Sigma p p^\top)$ is largest at $R = I$.
   - The residual is $(s-1)\,p_i$, so RMSD $= 0.1\sqrt{\sum|p_i-\bar p|^2/n} = 0.35647159774658$ Å.
   - TM-score at the fit, with $d_0 = 0.5$ Å ($L = 5$): 0.68940730842462.
3. **Mirror image.**
   - The set is centred scatter diag(18, 8, 2) with $n = 6$, against its reflection $x \to -x$.
   - The best proper rotation leaves $4\lambda_\mathrm{min}$ of squared distance, so RMSD
     $= 2\sqrt{\lambda_\mathrm{min}/n} = 2\sqrt{2/6} = 1.1547005383793$ Å.
   - Derivation: with $q = Mp$, $M$ a reflection, the cross-covariance is $\Sigma M$. Its best
     proper trace is the sum of the singular values with the smallest one's sign flipped.
   - The reflected fit is exact (0 Å), and the flag is raised.
4. **Mirror image of a planar set:** RMSD 0, no flag.
5. **Collinear set:** RMSD 0, `rotation_unique` false.
6. **Insertion codes 52 and 52A:** a translated copy pairs 5 of 5, RMSD 0.
7. **Near-collinear, ratio $10^{-8}$** (0.2.1): RMSD 0, `rotation_unique` true.
8. **Near-collinear, ratio $10^{-10}$** (0.2.1): RMSD 0, `rotation_unique` false.

Unit tests in `packs/science/src/linalg.rs` repeat cases 3 and 5 on the solver, and check that
det R = +1.

## Cross-check (reported, not a known answer)

ABL1 kinase, PDB 1IEP vs 3IK3, chain A (the site's example). `tm_score` reaches its least-squares
frame through `linalg::kabsch`, this instrument through `horn_superpose`. Both are Horn's method
written in the same lab, so the bit-identical agreement below shows the two are consistent; it is
not an independent validation. Mac and Linux give the same output hash for this run.

| | `kabsch_align` 0.2.0 | `tm_score` 0.1.2 |
|---|---|---|
| RMSD over the paired residues | 0.9861130349699814 Å | 0.9861130349699814 Å |
| TM-score in the least-squares frame | 0.9484031430411841 | 0.9484031430411841 (`tm_score_least_squares_frame`) |
| TM-score maximised | — | 0.9487030704488554 |

The lower-bound claim holds there: 0.9484 ≤ 0.9487.

I found **no published RMSD for a named structure pair** that I could cite with its exact
residue selection, so there is no published-pair known answer. That is an open gap. A published
pair with its CA list would make a fifth kind of case.

## Sources

- W. Kabsch, Acta Cryst. A32 (1976) 922–923 and A34 (1978) 827–828: the least-squares problem and
  the reflection correction.
- B. K. P. Horn, J. Opt. Soc. Am. A 4 (1987) 629–642: the quaternion solution. It was already
  implemented here and was not re-read for this version.
- Y. Zhang and J. Skolnick, Proteins 57 (2004) 702–710: the TM-score and $d_0(L)$, with the 0.5 Å
  floor of the TM-score program as documented in `tm_score`.
- A. Zemla, Nucleic Acids Res. 31 (2003) 3370–3374: GDT-TS cutoffs of 1, 2, 4 and 8 Å.
- No code was read from TM-align, TM-score, LGA, Biopython or any other implementation.

## What it does not cover

- **Sequence alignment.** Residues are paired by number or by order, never by aligning sequences.
- **Selenomethionine.** MSE recorded as HETATM is not a CA here, as before.
- **Multi-model files.** Refused; give one model.
