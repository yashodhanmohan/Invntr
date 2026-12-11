# `surface_finish`: procedural finish textures, with the roughness of the picture

The instrument draws a height map on a square tile for one of seven finishes, then writes the
textures a renderer needs (albedo, tangent-space normals, glTF metallic-roughness) and a 3D swatch.
Its numbers `ra_um` and `rq_um` are the mean absolute and RMS deviation of that height map from its
mean, over the whole tile.

The patterns, for a pixel at $(x, y)$ mm, depth $d$ and pitch $p$:

- knurled: $d\min(1 - |2u - 1|,\ 1 - |2v - 1|)$, $u = (x + y)/p$, $v = (x - y)/p$, mod 1 (a grid
  of pyramids);
- fdm_print: $d\sin(\pi\phi)$, $\phi = y/p$ mod 1;
- carbon_weave: $d\sin(\pi f_x)$ where $(i_x + i_y)$ mod 4 < 2, else $d\sin(\pi f_y)$, with $i$
  the cell index and $f$ the position in the cell (a twill);
- machined_swirl: $\tfrac{d}{2}(1 + \cos(2\pi r/p))$, $r$ the distance from the tile centre;
- anodized: hash noise, uniform over $d$; brushed_metal: hash streaks along rows; smooth: flat.

## What a second witness should check

The two known answers of 0.1.2 (smooth gives 0, knurling falls in a wide band) cannot see any of
these:

1. **Whether `ra_um` and `rq_um` are right for the pattern.** The knurl band (50 to 90 µm) would
   pass several wrong formulas. The periodic patterns have exact values on the sampled grid.
2. **What the numbers are.** They are areal statistics of a synthetic picture ($S_a$, $S_q$-like),
   not the profile $R_a$ of ISO 4287 and not a prediction of what a real knurling tool or printer
   leaves. The 0.1.2 summary called them "surface roughness metrics".
3. **"Tileable".** machined_swirl is centred on the tile and never repeats seamlessly. knurled and
   fdm_print repeat only over a whole number of pitches, carbon_weave over a whole number of 4-pitch
   repeats. The normal map wraps round the edges, so a seam also bends the normals there.
4. **`normal_unit_error`.** It is small by construction (each normal is divided by its length). It
   catches NaN and overflow, nothing else.
5. **Silent changes to inputs.** 0.1.2 clamped tile size, depth, pitch, roughness and metallic into
   range, wrapped a colour of 300 to 44 and replaced a malformed colour by the default.
6. **Under-sampling.** A pitch of a few pixels or less aliases, and the numbers are no longer those
   of the pattern.

## Version 0.2.0 (11 December 2026): what changed

- **Refused instead of clamped:** tile size or pitch at or below 0, negative depth, roughness or
  metallic outside 0 to 1, a resolution outside 32 to 1024, a colour that is not three whole
  numbers from 0 to 255.
- **New reading `seamless`**, with a warning when false. **Warning** when the pitch is under 4
  pixels.
- **Narrowed claim:** the summary says what `ra_um`/`rq_um` are and are not, and which finishes tile.
- Unchanged: every pattern, image and reading for inputs that were in range.

## Known answers (7 cases)

The exact values are finite sums of the pattern formulas above over the sampled grid, worked with
exact fractions or 30-digit mpmath before the run. None uses this program.

1. smooth: $R_a = R_q = 0$, unit normals. (0.1.2)
2. knurled, 128 px over 10 mm, pitch 1, depth 0.3: $R_a$ in [50, 90] µm, $R_q$ in [60, 110] µm.
   (0.1.2; case 4 pins it.)
3. fdm_print, 100 px over 10 mm, pitch 1 mm (10 samples a pitch), $d = 0.1$ mm: heights
   $d\sin(\pi k/10)$, mean $d\cot(\pi/20)/10$ (since $\sum_{k=0}^{N-1}\sin(\pi k/N) = \cot(\pi/2N)$),
   so $R_q = d\sqrt{1/2 - (\cot(\pi/20)/10)^2} = 31.83794$ µm; $R_a = 27.26543$ µm.
4. knurled, 100 px over 10 mm, pitch 1, depth 0.3: $u, v = (x \pm y)/10$ mod 1 on the integer
   grid. Exact sums give mean $\tfrac{17}{50}d$, $R_a = 63.6$ µm, $R_q = 76.13147$ µm. (The
   continuous pattern would give $R_q = d/\sqrt{18} = 70.71$ µm. The grid value differs because
   $x + y$ and $x - y$ always have the same parity.)
5. carbon_weave, 160 px over 16 mm (4 repeats of 4 pitches): every cell holds the heights of
   case 3 once per row or column, so $R_a$ and $R_q$ equal case 3's.
6. anodized, 256 px, $d = 0.05$ mm: uniform grain gives $R_a = d/4 = 12.5$ µm and
   $R_q = d/\sqrt{12} = 14.43376$ µm. This one is statistical: with 65536 pixels the standard
   error of $R_q$ is about 0.17 %, so the 1 % tolerance is about 5 standard errors. It also
   assumes the hash is uniform.
7. machined_swirl: `seamless` false.

Cases 3–6 pass on 0.1.2 too: they pin values that were right but unchecked. The fixes in 0.2.0 are
refusals and warnings, which a known answer (always a successful run) cannot exercise; they were
checked by direct runs: colour [300, 0, 0] refused, pitch 0.1 mm at 256 px over 20 mm warned,
knurled over 10.5 pitches `seamless` false.

## What it does not do

- Model any real process: tool geometry, feed, layer height, weave of real tow.
- Profile roughness along a line (ISO 4287 $R_a$), filtering, or cut-off lengths.
