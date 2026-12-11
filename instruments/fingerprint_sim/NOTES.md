# `fingerprint_sim`: fingerprint similarity and activity cliffs

The instrument reads each SMILES (with the parser of `smiles_graph` 0.2.0) and builds a circular
fingerprint in the Morgan style:

1. Each atom gets a type from its element, number of heavy neighbours, number of hydrogens,
   aromaticity and charge, hashed to a 64-bit number. Each type sets one bit.
2. For each round up to `radius`, each atom's number is re-hashed with its neighbours' numbers and
   the bond orders. Each new number sets one bit.
3. The numbers are folded into `n_bits` bits (number mod `n_bits`).

Then for every pair: Tanimoto $T = |A \cap B| / |A \cup B|$, Dice $2|A \cap B|/(|A| + |B|)$,
and, when both have an activity, SALI $= |\Delta| / (1 - T)$. A pair is an activity cliff when
$T \ge$ `cliff_sim_threshold` and $|\Delta| \ge$ `cliff_delta_threshold`.

## Not RDKit's Morgan fingerprint

The atom types and the hash are this lab's own. The bits, and so the Tanimoto values, are not
those of RDKit's Morgan/ECFP fingerprints, and a published Tanimoto for a pair of molecules does
not apply. What is the same is the behaviour: identical atom environments give identical bits,
and two molecules share a bit when they share an environment (or when two environments fold into
the same bit). Ring membership is not part of the atom type, unlike ECFP.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

- **SALI has no value at $T = 1$.** 0.1.2 divided by $\max(1 - T, 10^{-6})$, so two identical
  fingerprints with activities 5.0 and 7.5 had SALI $2.5 \times 10^6$. That number came from the
  clamp, not from the data. 0.2.0 gives no SALI there (known answer 6, with activities 4.0 and
  6.0).
- **Refused, where 0.1.2 gave a number or crashed:**
  - `n_bits` 0: 0.1.2 crashed (remainder by zero);
  - `radius` or `n_bits` that is not a whole number in range: 0.1.2 used the default instead
    (radius −1 became 2);
  - an activity that is not a number: 0.1.2 ignored "5" (a string) without notice;
  - cliff thresholds out of range (similarity outside 0 to 1, a negative activity difference).
- **New output:** `pairs_listed` (at most 200 pairs are listed; the counts, mean, minimum and
  maximum cover every pair).
- Readings for any other input are the same as 0.1.2 (checked on four molecules at radius 2,
  2048 bits).

## What makes the known answers possible

Because the hash is the lab's own, no known answer can come from a published fingerprint. Each
known answer instead counts the distinct atom environments by hand. It holds as long as those few
environments do not fold into the same bit, which the case then also checks (a fold collision
would make it fail). Case 7 needs no such assumption: folded to one bit, every molecule sets bit 0.

## What a second witness should check

1. **The hash and the atom type.** Read `circular_fp` in `packs/science/src/smiles.rs` and check
   that the type really includes element, degree, hydrogens, aromaticity and charge, and that the
   neighbour step includes bond order. The cases only see a few small molecules.
2. **Fold collisions.** With 1024 bits and a molecule of 50 environments, two environments share a
   bit fairly often. Similarity values then rise. A witness should measure how often for drug-sized
   molecules at the default size.
3. **Duplicate environments.** ECFP (as recalled, not re-read) drops an environment identical to one already seen in an
   earlier round; this program sets a bit for every round's number. That changes counts, not
   whether two molecules share bits, but it is a difference from ECFP.
4. **Stereo and isotopes.** The parser refuses isotope labels; stereo marks (@, /, \) do not
   change the fingerprint. Two stereoisomers have $T = 1$ (probed: F/C=C/F against F/C=C\F,
   and the two enantiomers of C[C@H](N)O).
5. **Large sets.** Every pair is compared: 1,000 molecules make about 500,000 pairs. Time was not
   tested above 3 molecules.

## Known answers (8 cases)

Cases 2-8 were fixed before the 0.2.0 code ran, by counting environments by hand. After the
two-machine check, case 6's activities were changed from 5.0 and 7.5 to 4.0 and 6.0, because with
the old values its inputs were those of case 1, so `invntr agree` saw one run, not two; the
expected readings (a cliff, no SALI) follow from $T = 1$ and $|\Delta| = 2$ by hand. On the 0.1.2
binary only case 6 fails (SALI 2,000,000 against none).

1. Two benzenes: $T = 1$, one cliff (kept from 0.1.2).
2. Ethane against propane at radius 0: types {C(H3)} and {C(H3), C(H2)}: $T = 1/2$, Dice $2/3$.
3. The same at radius 1: 2 and 4 bits sharing one: $T = 1/5$, Dice $1/3$.
4. Benzene against pyridine at radius 0: {c} and {c, n}: $T = 1/2$.
5. Ethane (5.0) and propane (6.5) at radius 0: SALI $= 1.5/0.5 = 3$, a cliff.
6. Two benzenes with activities 4.0 and 6.0: a cliff with no SALI.
7. One bit: $T = 1$ for any pair.
8. Ethane, propane, ethane at radius 0: pairs 1/2, 1, 1/2; mean 2/3.

## Sources

- The Morgan algorithm (H. L. Morgan, J. Chem. Doc. 5 (1965) 107) and ECFP (Rogers & Hahn,
  J. Chem. Inf. Model. 50 (2010) 742), recalled, not re-opened. SALI: Guha & Van Drie,
  J. Chem. Inf. Model. 48 (2008) 646, recalled.
- No code was read from RDKit or any other implementation.
