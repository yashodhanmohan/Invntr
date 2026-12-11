# `ph_speciation`: protonation states of an acid or base at one pH

From stepwise macroscopic $\mathrm{p}K_a$ values the instrument gives the fraction of each
protonation state at one pH. State $k$ has lost $k$ protons and has charge
`max_charge` $- k$. Its weight relative to the fully protonated state is

$$w_k = 10^{\,k\,\mathrm{pH} - (\mathrm{p}K_{a1} + \dots + \mathrm{p}K_{ak})}$$

and its fraction is $w_k / \sum_j w_j$. From the fractions:

- **net charge:** $\sum_k f_k\,(\text{max\_charge} - k)$;
- **buffer capacity** per mole of the compound: $\beta/C = \ln 10 \cdot \mathrm{Var}(k)$. Water's
  own $\mathrm{H^+}$ and $\mathrm{OH^-}$ are not included;
- **logD** $= \log P + \log_{10} f_0$, where $f_0$ is the fraction of the uncharged state. This
  assumes only the uncharged state enters the oil phase.

## What this model is not

- **Not microspecies.** A $\mathrm{p}K_a$ here belongs to a step (losing the first, second, ...
  proton), not to a site. Which group holds the proton, and tautomers, are not resolved. 0.1.2's
  summary said "microspecies"; that was wrong.
- **A zwitterion counts as uncharged.** Glycine's zwitterion has charge 0, so its logD is
  computed as if it partitioned like a neutral molecule. It does not; the logD of amino acids
  from this instrument is not meaningful.
- **Concentrations are taken as activities.** No ionic strength, temperature or solvent
  correction.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **logD is not cut off.** 0.1.2 set logD to logP − 30 whenever the uncharged fraction was below
  1e-30. $\mathrm{p}K_a$ 1, 2, 3 at pH 14 has an uncharged fraction near $10^{-36}$; 0.1.2 gave
  logD = logP − 30, 0.2.0 gives logP − 36.0000000000043 (known answer 5). The logarithm is now
  worked from the exponents, so it is exact however small the fraction.
- **No uncharged state, no logD.** With `max_charge` +2 and one $\mathrm{p}K_a$ the states are +2
  and +1. 0.1.2 gave logD = logP − 30; 0.2.0 gives no logD and a warning (known answer 6).
- **Refused, where 0.1.2 gave a number:** $\mathrm{p}K_a$ values out of rising order. 0.1.2
  sorted them without saying so, so [9.6, 2.34] was read as [2.34, 9.6].
- **New output:** `warnings`.
- Every other reading is bit for bit the same as 0.1.2 (checked on three inputs, including the
  two 0.1.2 known answers).

## What a second witness should check

1. **A published speciation table.** Every known answer is worked from the formula above. None
   compares with a measured or published distribution (for example phosphoric acid in a
   textbook table). A witness should take one and compare.
2. **The $\mathrm{p}K_a$ values themselves.** The instrument takes them as given. The glycine
   values in case 2 (2.34, 9.60) are common textbook values, not checked against a source here.
3. **Ties.** At pH = $\mathrm{p}K_a$ two states have the same fraction. `dominant_charge` then
   names the more protonated one (case 1 reports 0, not −1). That is a rule of this program.
4. **Many $\mathrm{p}K_a$ values close together.** Stepwise constants closer than about 0.6
   (the statistical factor $\log_{10} 4$ for two equal sites) are physically possible only with
   cooperativity. The instrument accepts them without comment. Equal values are accepted.
5. **Extreme pH.** Any finite pH is accepted, including pH 20. The model has no activity
   correction, so readings at a pH below 1 or above 13 describe the formula, not a real solution.

## Known answers (7 cases)

Cases 3-7 were fixed before the 0.2.0 code ran, by hand and by `check/expected.py` (exact
fractions, 40-digit decimals). On the 0.1.2 binary cases 5 and 6 fail (logD −29.0 and −28.5,
both logP − 30); the others pass.

1. Acetic acid, $\mathrm{p}K_a$ 4.76 at pH 4.76: charge −0.5, $\beta = \ln 10/4$, logD
   $= 2 + \log_{10} 0.5$ (kept from 0.1.2).
2. Glycine at its isoelectric pH $(2.34 + 9.60)/2 = 5.97$: the +1 and −1 weights are equal, so
   the net charge is 0 (kept).
3. $\mathrm{p}K_a$ 4 and 6 at pH 5: weights 1 : 10 : 1, fractions 1/12, 5/6, 1/12, charge −1,
   $\beta = \ln 10/6$.
4. $\mathrm{p}K_a$ 4 at pH 6: uncharged fraction 1/101, logD $= 2 - \log_{10} 101$.
5. $\mathrm{p}K_a$ 1, 2, 3 at pH 14: logD $= 1 - \log_{10}(1 + 10^{13} + 10^{25} + 10^{36})$.
6. $\mathrm{p}K_a$ 9, max charge +2: no uncharged state, no logD.
7. Amine $\mathrm{p}K_a$ 10.6 at pH 7.4: charge $1/(1 + 10^{-3.2})$.

## Sources

- Henderson-Hasselbalch and the buffer capacity $\beta = \ln 10\,C\,\mathrm{Var}(k)$ are
  textbook results (recalled, no source opened). The variance form follows from
  $\beta = dC_b/d\mathrm{pH}$ with $C_b$ the protons removed per mole, $C\,\langle k \rangle$.
- No code was read from any other implementation.
