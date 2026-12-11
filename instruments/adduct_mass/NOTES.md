# `adduct_mass`: ESI adduct m/z and neutral mass

The instrument converts one way or the other between the neutral monoisotopic mass $M$ of a
molecule and the m/z of one of its electrospray ions:

$$m/z = \frac{k\,M + \Delta}{|z|}$$

- $k$ is 1, or 2 for the dimers $[2M+H]^+$ and $[2M-H]^-$.
- $|z|$ is 1, or 2 for $[M+2H]^{2+}$ and $[M-2H]^{2-}$.
- $\Delta$ is the mass the adduct adds (or takes away, when negative). It is built from:
  - the proton mass, for adding or removing $\mathrm{H^+}$;
  - a neutral atom or molecule's mass minus one electron mass for a cation added ($\mathrm{Na^+}$,
    $\mathrm{K^+}$, $\mathrm{NH_4^+}$);
  - plus one electron mass for an anion added ($\mathrm{Cl^-}$).

The 14 adducts are fixed (see the manifest). The m/z of a negative ion is given and reported as a
positive number. `ppm_error` is $(M - M_\mathrm{ref})/M_\mathrm{ref} \times 10^6$, on the neutral
mass, whichever way the conversion ran.

## Version 0.2.0 (11 December 2026): what changed for a user of 0.1.2

The arithmetic is unchanged: every reading 0.1.2 gave for a valid input is the same. What changed:

- **Refused, where 0.1.2 gave a number:**
  - a neutral mass lighter than what the adduct takes away. 10 Da as $[M-H_2O-H]^-$ gave
    m/z −9.0178;
  - a reference mass of 0. 0.1.2 gave `ppm_error` 0.0;
  - a negative reference mass;
  - a result too large to represent. m/z 1.7e308 as $[M+2H]^{2+}$ gave a null neutral mass
    without an error.
- **Declared outputs:** `adduct`, `direction`, `polarity` and `multimer` were already given;
  now the manifest lists them.
- **The manifest lists the 14 adducts** as the only values `adduct` takes.

## What a second witness should check

1. **The proton mass.** The program uses CODATA 2018 (1.007276466621 u). CODATA 2022 gives
   1.0072764665789 u, 4.2e-11 u less. The known answers are worked with the 2022 value and allow
   1e-9 Da, so they cannot see this difference. It is 4e-5 ppm at m/z 1000.
2. **Adducts with no known answer of their own.** Only 8 of the 14 have a case: [M+H]+, [M+Na]+,
   [M-H]-, [M+2H]2+, [M+Cl]-, [2M+H]+, [M+FA-H]- and [M-2H]2-. The other mass shifts were checked
   only by `check/table_diff.py`, which compares all 14 with values computed from the NIST and
   CODATA tables (largest difference 8.4e-11 Da, all from the proton mass). A witness should
   re-derive the shifts of the other six ([M+K]+, [M+NH4]+, [M+H-H2O]+, [M+ACN+H]+,
   [M-H2O-H]-, [2M-H]-) from their formulas.
3. **Ionisation energy.** A cation added is taken as the atom's mass minus one electron. The
   binding energy of that electron (5.1 eV for Na, about 5e-9 u) is left out. So is the
   difference between a proton and a hydrogen atom less an electron (13.6 eV, 1.5e-8 u). Both are
   far below any instrument's accuracy, but they are approximations.
4. **What the instrument does not know.** It does not check that $M$ belongs to any real
   molecule, or that the adduct is plausible for it. A wrong adduct gives a precise wrong mass.
5. **Very large or very small masses.** The refusals for an m/z at or below zero and for numbers
   too large to represent were probed by hand (see the 0.2.0 changes above). No case covers them, because a
   known answer must be a successful run.

## Known answers (8 cases)

The masses were fixed before the 0.2.0 code ran, by `check/expected.py` (40-digit decimals). All
8 cases pass on the 0.1.2 binary too: 0.1.2's arithmetic was right, its defects were the
refusals above.

1. Caffeine 194.080376 as [M+H]+: m/z 195.087652 (kept from 0.1.2).
2. Aspirin [M-H]- at m/z 179.034982: $M$ = 180.042259 (kept).
3. Caffeine as [M+Na]+: 217.069597 (kept).
4. $M = 1000$ as [M+2H]2+: $(1000 + 2 m_p)/2 = 501.0072764665789$.
5. Caffeine as [M+Cl]-: $194.080376 + 34.968852682 + m_e = 229.0497772619$ (the electron is
   added).
6. [2M+H]+ at m/z 389.168028: $M = (389.168028 - m_p)/2 = 194.0803757667$; $-0.0012020$ ppm
   from 194.080376.
7. Aspirin as [M+FA-H]-: $180.042259 + m(\mathrm{CH_2O_2}) - m_p = 225.0404618370$.
8. [M-2H]2- at m/z 400: $M = 800 + 2 m_p = 802.0145529331578$.

## Sources

- Atom masses: NIST, "Atomic Weights and Isotopic Compositions for All Elements",
  https://physics.nist.gov/cgi-bin/Compositions/stand_alone.pl?ele=&ascii=ascii2&isotype=all
  (downloaded 11 December 2026). The program's H, C, N, O, Na, K and Cl masses equal the page's.
- Proton and electron mass in u: NIST CODATA 2022, https://physics.nist.gov/cgi-bin/cuu/Value?mpu
  and https://physics.nist.gov/cgi-bin/cuu/Value?meu (read 11 December 2026).
- No code was read from any other implementation.
