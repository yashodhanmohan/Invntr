# Provenance

Every open-source source this repository read, ported or copied. Ported and copied files carry a header tag:
`// Provenance: <project> <path> @ <commit> (<SPDX>), ported`.

| Date | Project | Licence (SPDX) | URL @ commit or tag | What (read / ported / copied) | Our files |
|---|---|---|---|---|---|
| 2026-11-18 | Palabos, Python cylinder-flow teaching example (Jonas Latt) | GPL-3.0-or-later (to confirm against the file header) | https://palabos.unige.ch, no specific commit: recalled, not fetched | read: the inlet / outlet scheme (outflow copy, velocity inlet with density from the populations, non-equilibrium bounce-back on the inlet column) | `packs/core/src/bin/bench-channel2d.rs` (written fresh in Python, since re-written in Rust) |
| 2026-11-21 | SolidCraft (tangency-labs) | Apache-2.0 | https://github.com/tangency-labs/solidcraft @ 476a0e6f1fbeab1e30270c6af95ef72705751f45, `crates/viewport-gpu/shaders/viewport.wgsl` | ported: `sky_lit`, `finished` (split-sum metal/dielectric mix), `pbr_neutral`, the silhouette term of `solid`, `occlusion_term`, the analytic studio of the reflections mode; Z up turned to Y up; their prefiltered HDR maps and DFG table replaced by the analytic studio and Karis's fit; AO moved to its own pass with a blur | `crates/view/src/view.wgsl`, `crates/view/src/render.rs` |
| 2026-11-21 | SolidCraft (Tangency Labs); its kernel solidcore, a Rust port of SMLib / SM_API from NVIDIA's USD BRep | MIT OR Apache-2.0; Apache-2.0 | https://github.com/tangency-labs/solidcraft release v0.45.0, asset `solidcraft-cli-0.45.0-macos-universal.zip` (sha256 485db24e...96f02; arm64 slice b63e8b78...24cc) | wrapped, not copied: the CLI binary is fetched by `instruments/solid/install.sh` into a git-ignored `bin/` and run as a program | `instruments/solid/` |

| 2026-11-21 | MIL-HDBK-5J, Metallic Materials and Elements for Aerospace Vehicle Structures (US DoD, 31 Jan 2003) | US Government work; cover: "Distribution Statement A. Approved for public release; distribution is unlimited" | read from an everyspec.com copy (the primary host, DLA ASSIST, needs a login); master's call: kept, because the release statement is printed on the document itself; check against an official copy when one is at hand | data transcribed as printed, page cited per value: AISI 301 (five tempers), 6061-T6 (sheet, drawn tube, extrusion, S-N law), 7075-T6, Ti-6Al-4V | `instruments/material/library.json` |
| 2026-11-21 | NASA TN D-2899, Illg and Castle, July 1965 (NTRS 19650019034) | US Government work; NTRS: public, government public use permitted | https://ntrs.nasa.gov/citations/19650019034 | data transcribed: AISI 301 50 % cold reduced, Table I and the 35 unnotched fatigue points of Table IV(d) | `instruments/material/library.json` |
| 2026-11-21 | Shigley's Mechanical Engineering Design, 8th ed., chapter 7 (publisher's free sample chapter) | copyrighted: read only | highered.mheducation.com sample chapter 7 | formulas used (surface, size and reliability factors); a selftest reproduces the numbers of Example 7-1, not its text; two limits (the size factor's range, the 1400 MPa cap on 0.5 S_ut) are from the agent's recall, to be checked against a page | `packs/core/src/bin/bench-material.rs`, `instruments/material/instrument.json` |

| 2026-11-22 | gmsh 4.14.0 (Python wheel; includes OpenCASCADE 7.8, LGPL-2.1 with the OCCT exception by the agent's recall); scikit-fem 11.0.0; PyAMG 5.2.1 | GPL-2.0-or-later; BSD-3-Clause; MIT (read from the wheels' metadata) | https://gmsh.info; https://github.com/kinnala/scikit-fem; https://github.com/pyamg/pyamg | the first, Python version wrapped all three as pinned wheels. Today only gmsh is used: the standalone 4.14.0 program, fetched by `instruments/fea3d/install.sh` and run as a separate process for geometry, STEP and meshing. scikit-fem and PyAMG are not used since the instrument was re-written in Rust (own elements, own solver) | `instruments/fea3d/`, `packs/core/src/bin/bench-fea3d.rs` |

| 2026-11-22 | Halvorsen, "Fundamental issues in nonlinear wideband-vibration energy harvesting", arXiv:1603.01909 | arXiv licence: read only | https://arxiv.org/abs/1603.01909 | read: the lumped piezoelectric harvester equations (eqs. 1-5, 9), written fresh; admission checks its power formula | `packs/core/src/bin/bench-dynamics.rs` |
| 2026-11-22 | PVDF and PZT-5A constants: Micromachines 15 (2024) 274, Table 2; Sensors 11 (2011) 7285, Table 5 (both CC BY, by the agent's reading); J. Mater. Chem. A (2017) doi 10.1039/c6ta09590a | CC BY; CC BY; not checked | PubMed Central pages cited in `instruments/dynamics/NOTES.md` | numbers only, as stated assumptions of the HV-1 case | `instruments/dynamics/hv1/patch_constants.py` (a script of the first study; no longer in the repository) |
| 2026-11-22 | PZT-5A constants and density: Sensors 11 (2011) 7285, Tables 2 and 5; PVDF constants and density: Micromachines 15 (2024) 274, Table 2; PVDF permittivity: J. Mater. Chem. A (2017) doi 10.1039/c6ta09590a | CC BY; CC BY; not checked | https://pmc.ncbi.nlm.nih.gov/articles/PMC3231675/ , https://pmc.ncbi.nlm.nih.gov/articles/PMC10891705/ | numbers with citation: the two built-in patch materials | `packs/core/src/bin/bench-transducer.rs` |
| 2026-11-22 | Machu, Rubes, Sevecek, Hadas, Sensors 21 (2021) 6759: a PZT-5A bimorph's and a PVDF unimorph's geometry and materials (Tables 1-2), the unimorph's measured resonance (section 3.3) | CC BY 4.0 | https://pmc.ncbi.nlm.nih.gov/articles/PMC8539789/ | numbers with citation: two admission cases | `instruments/transducer/instrument.json` |
| 2026-11-22 | Erturk and Inman, Smart Mater. Struct. 18 (2009) 025009: a bimorph's published resonances | (c) IOP, free to read on the author's lab site: read only | doi 10.1088/0964-1726/18/2/025009 | compared with in the agent's lab (agreement within 0.4 %); the figures are not kept (the master removed the two cases that held them) | none |
| 2026-11-22 | SciPy 1.16.1 (`linalg.eigh`, `optimize.brentq`), NumPy 2.3.2 | BSD-3-Clause | PyPI wheels, pinned | were dependencies of the first, Python version; not used since the instrument was re-written in Rust with its own eigen-solver and root finder | none now |
| 2026-11-23 | ngspice 47 (the simulator; built from the source tarball `ng-spice-rework/47/ngspice-47.tar.gz`, pinned by sha256 in `install.sh`, into a git-ignored `bin/`; not committed) | Modified BSD for the code used (`bin/COPYING` lists the exceptions) | https://ngspice.sourceforge.io | called as a program | `instruments/circuit/install.sh`, `packs/core/src/bin/bench-circuit.rs` |
| 2026-11-23 | The BAS70 diode model card, from ngspice's own example `examples/tclspice/tcl-testbench3/FB14.cir` | in the ngspice tree under its licence; the card's first author is not stated there | same tarball | copied as the library part `BAS70` | `packs/core/src/bin/bench-circuit.rs` |
| 2026-11-23 | Two diode makers' datasheets (BAT54, BAS416), read for the HV-1 electrical case | vendor datasheets: read only | cited in the case file | figures used in the agent's and the master's labs only; the case files were moved out of the repository (`lab/w6-hv1/`) | none |


## Absorbed app crates

Crates copied from the SciCraft app repositories (our own code). Each copy keeps its tests; the
source repository and commit are in the copy's commit message and here.

| Date | Crate here | From | Commit | Tests (app → bench) |
|---|---|---|---|---|
| 2026-11-18 | `crates/chem` (`bench-chem`) | PotionCraft `crates/chem` (`potioncraft-chem`) | 8e65d5e | 88 → 88 |
| 2026-11-18 | `crates/fea` (`bench-fea`) | ForgeCraft `crates/fea` | bd7bfda9 | 57 → 57 |
| 2026-11-18 | `crates/nmr`, `crates/depict` | PotionCraft `crates/nmr`, `crates/depict` | 8e65d5e | 48 → 48 |
| 2026-11-18 | `crates/core`, `crates/bio`, `crates/formats`, with `tests/corpus`, `tests/oracle` | LifeCraft `crates/core`, `crates/bio`, `crates/formats`, `tests/` | a309dbf | 504 → 504 |
| 2026-11-18 | `crates/life-engine`, `crates/life-automation`, with `docs/life/roadmap-5-year.md` | LifeCraft `crates/engine`, `crates/automation`, `docs/roadmap-5-year.md` | a309dbf | 238 → 238 (with PotionCraft's two engines below: 288 → 288) |
| 2026-11-18 | `crates/potion-engine`, `crates/potion-automation` | PotionCraft `crates/engine`, `crates/automation` | 8e65d5e | 50 → 50 |
| 2026-11-18 | `crates/draft-{color,geom,dxf,dwg,doc,constraints,fonts,render,engine,io,mcp,cli}` (`bench-draft-*`), with `examples/draft/apartment.dxf`, `docs/draft/control-protocol.md` | DraftCore `crates/*`, `apps/cadcraft-cli` (CADCraft a3d9348f plus the family's fixes) | ef4dfddf | (see below) |
| 2026-11-18 | `crates/forge-cad` | ForgeCraft `crates/cad` | bd7bfda9 | |
| 2026-11-18 | `crates/forge-draft`: `fea.rs`, `fea/`, `cadview.rs` | ForgeCraft `crates/engine/src/cmd/{fea,cadview}` | bd7bfda9 | 27 → 27 |
| 2026-11-18 | `crates/mason-{scene,rules,flow}` | MasonCraft `crates/{scene,rules,flow}` | 483989c | |
| 2026-11-18 | `crates/mason-draft`: `site.rs`, `rules.rs`, `flow.rs`, `program.rs`, `tests/*_commands.rs` | MasonCraft `crates/engine/src/cmd/*`, `crates/engine/tests/it/*_commands.rs` | 483989c | 31 → 31 |

### Local changes to the drafting crates

The Bench's drafting crates are DraftCore's, renamed, with two additions (both small, both marked
in the code):

1. `draft-engine` `DocState::app` ([`AppData`]): per-drawing state for command crates outside the
   engine. ForgeCraft's FEA study lives there instead of in a field of the engine.
2. `draft-doc` `site_rules`, `site_flows`, `site_program` and their DXF records in `draft-io`
   (MasonCraft's site data). Written as `CADCRAFT_RULES` / `_FLOWS` / `_PROGRAM`; drawings MasonCraft
   saved under `MASONCRAFT_*` still open with their data.

Drawings the Bench writes name the application `CADCRAFT`, as DraftCore does. ForgeCraft and
MasonCraft wrote `FORGECRAFT` / `MASONCRAFT`: their own data in older drawings (constraints, layer
states, plot styles) is not read back by the Bench, except MasonCraft's site data above.

### App edits to the shared drafting files, checked file by file

Each app file was three-way merged into DraftCore (base: the app's fork point, `a3d9348f` for
MasonCraft and `865fa9a` for ForgeCraft; names normalised). 80 MasonCraft and 63 ForgeCraft files
carry edits DraftCore lacks. With formatting and import order ignored (the rename re-sorts imports;
the apps' rustfmt line width differs), they fall into:

- **Ported here** (in both apps, newer than DraftCore): Thai and other ligature glyphs keep all their
  characters (`draft-fonts` `complex.rs`, `lib.rs` `TextGlyph::tail`, `ttf.rs`; `draft-io` `pdf.rs`),
  with the tests `draft-io/tests/pdf_text.rs`, `tests/support/pdf_read.rs`, `draft-mcp/src/tests.rs`
  the macOS fixes to `draft-engine/tests/read_file_unicode.rs` and the CLI's `tests/it/usage.rs`,
  and `tests/it/mcp_connect.rs`. The three macOS failures DraftCore has (Thai marks, non-Unicode
  names twice) pass here.
- **Moved to the app crates:** command registration and FEA state (ForgeCraft: `cmd.rs`, `lib.rs`,
  `doc_state.rs`, engine `Cargo.toml`); site data (MasonCraft: `doc`, `io`, above); MasonCraft's
  sample site drawing (`sample.rs` `site()`, now `bench-mason-draft::sample`).
- **Not taken, on purpose:**
  - features the apps removed from their copies that DraftCore keeps: REFEDIT's working set
    (`props.rs`, `oops.rs`, `select.rs` …), drawing compare export, GD&T tolerance frames
    (`draw.rs`), AutoLISP (ForgeCraft's rewritten tests);
  - MasonCraft's older form of the table data-link fix (`table/breaks.rs`), which DraftCore has in
    the family form;
  - app names in text and file markers (`MASONCRAFT_*`, "MasonCraft Stroke").

### The window (2026-11-18)

| Date | Crate here | From | Commit | Note |
|---|---|---|---|---|
| 2026-11-18 | `crates/view/src/render.rs` | ForgeCraft `crates/ui-egui/src/view3d.rs` (our own, MIT OR Apache-2.0) | bd7bfda9 | ported: the off-screen target, vertex layout, face and edge shading; the perspective camera, MSAA and headless readback are new |
| 2026-11-18 | `instruments/molecule3d` | uses RDKit (BSD-3-Clause) as a dependency, through `uv` | rdkit 2025.3.6 | not copied |
| 2026-11-24 | Anastasio & Marchesiello, "Vibration dataset of a cantilever beam with gap nonlinearity", Politecnico di Torino, Zenodo doi 10.5281/zenodo.19205934 v1.0 | CC BY 4.0 | https://zenodo.org/records/19205934 (data.zip md5 84b170221d9908fa430eeb5f64061b7d) | raw CSVs read in the ignored lab only; Table 1 geometry and masses used as inputs | `instruments/measure`, `src/calibrate.rs` named case |
| 2026-11-24 | SciPy 1.16.1, NumPy 2.3.2, matplotlib 3.10.0 | BSD-3 / BSD-3 / PSF-style | PyPI, pinned | were dependencies of the first, Python version; not used since the instrument was re-written in Rust | none now |
| 2026-12-05 | `instruments/steam_if97` | IAPWS R7-97(2012), *Revised Release on the IAPWS Industrial Formulation 1997 for the Thermodynamic Properties of Water and Steam* (equations and verification tables, reproduced with attribution as IAPWS permits) | the release PDF | read; implemented from the release in Rust, no code ported; written by a second agent of this lab and reviewed here (its `NOTES.md` lists every section used) |
| 2026-12-05 | `instruments/heat_exchanger` | Lienhard & Lienhard, *A Heat Transfer Textbook* 6th ed. (2024); Incropera et al.; Shah & Sekulić (2003); Shah & London (1978); Bowman, Mueller & Nagle (1940); Bačlić (1978); Gnielinski (1976) and the others its `NOTES.md` lists | books and papers | read: published equations and worked examples used as known answers; no code ported; written by a second agent of this lab and reviewed here |
| 2026-12-06 | `instruments/chem_equil_gibbs` | NASA CEA `data/thermo.inp` (9/8/2021, NASA Glenn Research Center, Apache-2.0, https://github.com/nasa/cea); Gordon & McBride (1994, 1996) NASA RP-1311 Parts 1–2; McBride, Zehe & Gordon (2002) NASA/TP-2002-211556; NASA CEA2 reference outputs (`9/09/04` data) | `nasa/cea` `data/thermo.inp` (Apache-2.0) & NASA publications | 8-element (`Ar`, `C`, `Cl`, `H`, `He`, `N`, `O`, `S`) subset of `data/thermo.inp` embedded verbatim in `src/nasa9_data.inp` (Apache-2.0 attribution retained); solver written clean-room in Rust using pinned `libm = "=0.2.15"`; reviewed and cross-machine verified here |
| 2026-12-06 | `instruments/xrd_powder` | International Tables for Crystallography Vol. C (1992) Table 6.1.1.4 & 4.2.2.1; Hovestreydt (1983) *Acta Cryst.* A39 (`O2-`); DABAX (`oasys-kit/DabaxFiles`, MIT: `f0_CromerMann.dat`, `f1f2_BrennanCowan.dat`); CCTBX (`it1992.cpp`, BSD-3-Clause); Brennan & Cowan (1992); Hölzer et al. (1997); NIST SRM 640g & 676a certificates; Cullity & Stock (2001) | DABAX (MIT), CCTBX (BSD-3-Clause), NIST certificates & IT Vol. A/C | public tabular scattering-factor, anomalous-dispersion, and wavelength constants encoded in Rust (`src/form_factors.rs`, `src/constants.rs`) with MIT/BSD-3-Clause attribution; solver written clean-room in Rust using pinned `libm = "=0.2.15"`; reviewed and cross-machine verified here |
| 2026-12-06 | `instruments/rf_sparam_network` | Kurokawa (1965) *IEEE Trans. MTT*; Frickey (1994) *IEEE Trans. MTT*; Marks & Williams (1995) *IEEE Trans. MTT* (critique/caveat); Redheffer (1962); Edwards & Sinsky (1992); Orfanidis *Electromagnetic Waves and Antennas* (1999–2010, Ch. 12–13); Pozar *Microwave Engineering* 4th ed. (2012, Ch. 4–5, 12) | papers & textbooks | read: published formulas and worked examples used as known answers; no code ported; written clean-room in Rust using pinned `libm = "=0.2.15"`; reviewed and cross-machine verified here |
| 2026-12-10 | `instruments/rna_fold` | Turner 2004 nearest-neighbour parameters transcribed from the NNDB HTML pages (Turner & Mathews 2010, NAR 38:D280; https://rna.urmc.rochester.edu/NNDB/) and the papers they cite: Mathews et al. 2004 PNAS 101:7287 (multibranch a = 9.3, c = -0.9 for dynamic programming), Lu, Turner & Mathews 2006 NAR 34:4912 (enthalpies) | published measured/fitted values (facts); NNDB states no licence for its downloadable files, which were not used | read and transcribed into this package's own TSV format; algorithm (Zuker, McCaskill) written fresh. An earlier draft bundled 30 RNAstructure 6.6 data files (GPL-2.0); they were removed before publication and only compared against afterwards (NOTES.md lists the 321 differences) | `instruments/rna_fold/` |
| 2026-12-10 | `instruments/d6_eos` | Colonna, Nannan & Guardone, Fluid Phase Equilib. 263 (2008) 115–130 (the D6 Span-Wagner equation), coefficients transcribed from N. R. Nannan, PhD thesis TU Delft 2009, Sec. 3.3.3 (Eqs. 3.17–3.18, Tables 3.13–3.15); check states from Colonna, Guardone & Nannan, Phys. Fluids 19 (2007) 086102 Tables III and V, and the 4TU dataset doi:10.4121/e29d584f-601a-43f3-a1c6-32ffe5770436; cross-checks against CoolProp 8.1.0's documented D6 critical point and triple-point pressure | published coefficients and values (facts); CoolProp is MIT, and only its documentation was read | read and transcribed; Γ written fresh from its exact Helmholtz-derivative form; no code read or copied from CoolProp or any other implementation. Deps: serde_json, libm 0.2.15 (MIT/Apache-2.0) | `instruments/d6_eos/` |
| 2026-12-11 | `instruments/fusion_reactivity` | Bosch & Hale, Nucl. Fusion 32 (1992) 611 (paper and 1993 erratum not opened); formula from arXiv:2506.06672 App. E (Eqs. E1–E3) and UWFDM-1268 (Heltemes, Moses, Santarius 2005) Eqs. 3–5; coefficients from TRITA-ALF-2003-02 (Johansson, KTH 2003) App. A p. 44, D-T also arXiv:2506.06672, all also UWFDM-1268 Table 5 (3 s.f.); B_G also Xie, arXiv:2410.18054 Fig. A.2; validity ranges UWFDM-1268 Table 7; known answers UWFDM-1268 Table 6, de Souza et al. PRC 99 014619 (2019) Table IV, NACRE II (Xu et al. NPA 918 (2013) 61) Tables 4, 5, 7, 9, NRL Plasma Formulary 2019 p. 45; Q-values AME2020 (Chin. Phys. C 45 030002/030003) | published coefficients and values (facts); TRITA prints them as a Maple listing, from which only numbers were taken | read and transcribed; written fresh from the published formula; no code read or copied from PlasmaPy or any other implementation. Deps: serde_json, libm 0.2.15 (MIT/Apache-2.0) | `instruments/fusion_reactivity/` |
| 2026-12-11 | `instruments/fusion_power_balance` | Wurzel & Hsu, Phys. Plasmas 29, 062103 (2022) (arXiv:2105.10954v4) Eqs. 6, 7, 11, 16, 22, D1–D2, Tables II, III, VI; NRL Plasma Formulary 2019 pp. 44, 58; MIT PSFC Magnetic Fusion Energy Formulary 2014 Secs. 11, 12.2–12.3 (quoting Wesson, Tokamaks 3rd ed. pp. 10–11, and the Bosch–Hale 1992 coefficients); ITER FDR Plant Description Document ch. 4 Table 4.3.1-1 | published formulas and values (facts); documents read only | read; written fresh from the equations; no plasma-library code read or copied. Deps: serde_json, libm 0.2.15 (MIT/Apache-2.0) | `instruments/fusion_power_balance/` |
| 2026-12-11 | `instruments/plasma_current_diffusion` | NRL Plasma Formulary 2019 pp. 29, 34, 36–37; Fitzpatrick, Nucl. Fusion 66, 016012 (2026) Eqs. 8, 14, Table 1 (CC BY 4.0); MIT PSFC Magnetic Fusion Energy Formulary 2014 Secs. 5.6.1, 10.3, 10.7 (quoting Wesson pp. 71–72 and Freidberg pp. 281, 538–539); ITER FDR Plant Description Document ch. 4 Table 4.3.1-1 | published formulas and values (facts); documents read only | read; written fresh; no plasma-library code read or copied. Deps: serde_json, libm 0.2.15 (MIT/Apache-2.0) | `instruments/plasma_current_diffusion/` |
