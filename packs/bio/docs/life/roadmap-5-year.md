# LifeCraft: five-year roadmap (2027 to 2031)

**Status:** plan, 2026-11-09. **Owner:** Superlinear.
**Language:** this document uses the writing rules of ASD-STE100 (Simplified Technical English):
short sentences, one topic for each sentence, active voice, and simple words. A licensed STE
checker did not examine this document.

The data in this document is also in the code: `crates/engine/src/roadmap.rs`. The command
`app.roadmap` gives the same list to agents. If the two are different, the code is correct.

---

## 1. Purpose

This document tells what LifeCraft must do in five years. It also tells where each function goes
in the screen.

The goal: a person in a biology lab, or in a lab near biology, opens LifeCraft every day. The
person uses it for DNA, proteins, data, samples and records. The person does not need a different
program for each task.

## 2. Who uses LifeCraft

| User | Daily work | What the user needs from LifeCraft |
|---|---|---|
| Bench scientist | Clones genes, does PCR, measures samples | DNA design, cloning, plots, statistics, a notebook |
| Lab manager | Keeps samples, orders, safety and records | Inventory, freezer boxes, protocols, records |
| Core facility or process engineer | Runs instruments and bioreactors for other people | Instrument data, batch records, trends, design of experiments |
| Student or teacher | Learns methods, does lab classes | Clear tools, calculators, examples, no cost |
| Automation engineer or AI agent | Runs work from scripts and liquid handlers | The same functions as commands (CLI and MCP) |

## 3. Product rules

These rules apply to all modules.

1. **Free and local.** LifeCraft works on the computer of the user. It works with no network. A
   network function (for example, a search at NCBI) starts only when the user asks for it.
2. **Open files.** LifeCraft reads and writes the formats that labs use now (GenBank, FASTA, CSV,
   FCS, OME-TIFF, PDB). The user can always take the data out.
3. **One application.** Each module is a workspace tab in one window. The modules share the
   documents, the samples and the records.
4. **Everything is a command.** Each function is a command. The menus, the CLI and AI agents
   (MCP) use the same commands.
5. **Correct before fast.** Each scientific result has a test against an independent reference
   (for example, Biopython). LifeCraft does not show a number that it did not examine.
6. **No false promises.** A function that is not ready shows "Coming soon" and a target year. It
   does not show data that looks real.

## 4. The screen plan (real estate)

### 4.1 The parts of the window

```
┌──────────────────────────────────────────────────────────────────────────────┐
│ File  Edit  <Module menu>  Tools  Windows  Help                    (menu bar) │
├──────────────────────────────────────────────────────────────────────────────┤
│ Sequence │ Protein │ Analyze │ Imaging │ Lab │ Process           (workspaces) │
├──────────────────────────────────────────────────────────────────────────────┤
│ doc1.gb × │ doc2.gb × │ +                                       (documents)  │
├───────────────────────────────────────────────────┬──────────────────────────┤
│                                                   │ Panels of the module     │
│   Main view of the module                         │ (Features, Enzymes,      │
│   (map, table, plot, image, notebook page)        │  Primers, History ...)   │
│                                                   │                          │
├───────────────────────────────────────────────────┤                          │
│   Second view (sequence, data table, details)     │                          │
├───────────────────────────────────────────────────┴──────────────────────────┤
│ Status: selection, length, GC, and so on                         (status bar) │
└──────────────────────────────────────────────────────────────────────────────┘
```

### 4.2 Rules for the screen

1. **Six workspaces, not more.** The workspace row has six tabs: Sequence, Protein, Analyze,
   Imaging, Lab and Process. A new function goes into one of these six. It does not get a seventh
   tab.
2. **One module menu.** The third menu has the name of the workspace that is open. It shows
   only the functions of that workspace.
3. **Tools are global.** The Tools menu holds functions that all workspaces use: calculators,
   recipes, plate maps and the assistant.
4. **Panels show work, not plans.** The right panel area holds only functions that work. It does
   not hold "Coming soon" panels.
5. **The start page.** When no document is open, the main view shows a start page. The start page
   has Open and New, the recent files, and the next functions that will come.
6. **Help shows the plan.** Help > Roadmap shows all of this document, with the status of each
   function.

### 4.3 Where each workspace puts its functions

| Workspace | Main view | Second view | Panels | Typical documents |
|---|---|---|---|---|
| Sequence | Plasmid map | Sequence | Features, Enzymes, Primers, History | GenBank, FASTA, .dna, .ab1 |
| Protein | 3D structure or domain map | Protein sequence | Properties, Domains, Mutations | FASTA, PDB, mmCIF |
| Analyze | Plot | Data table | Statistics, Fit, Format | CSV, plate files, qPCR files, FCS |
| Imaging | Image | Measurements | Channels, Objects, Calibration | OME-TIFF, TIFF, PNG |
| Lab | Notebook page or inventory list | Details | Links, Attachments, Locations | LifeCraft notebook and inventory |
| Process | Run trend plot | Run table | Parameters, Batch record, DoE | CSV, OPC-UA exports, batch records |

## 5. The roadmap

Each function has an identifier (ID). The ID does not change. The code uses the same ID.

**Status words.** "Done" means that LifeCraft has the function now. "Coming soon" means that the
function has an entry point in the screen now, but it does not work yet. "Planned" means that the
function has no entry point yet.

### Done (2026)

LifeCraft has these functions now. The IDs SEQ-00a to SEQ-00i, SEQ-01 to SEQ-05 and PLT-00a are in the code.

| ID | Function | Entry point |
|---|---|---|
| SEQ-00a | Open and save GenBank, FASTA and SnapGene files | File > Open |
| SEQ-00b | Plasmid map (circular and linear) | Map panel |
| SEQ-00c | Sequence view with translations | Windows > Sequence |
| SEQ-00d | Restriction enzymes and cut sites | Windows > Enzymes |
| SEQ-00e | Open reading frames | Sequence > Show ORFs |
| SEQ-00f | Find DNA and protein sequences | Edit > Find |
| SEQ-00g | Edit bases and features, with undo | Windows > Features |
| SEQ-00h | Primer design and Tm | Sequence > Design Primers |
| SEQ-00i | PCR simulation | Sequence > Run PCR |
| SEQ-01 | Cloning simulation: restriction and ligation, Gibson, Golden Gate | Sequence > Clone... |
| SEQ-02 | Virtual agarose gel | Sequence > Simulate Gel... |
| SEQ-03 | Construct history | Windows > History |
| SEQ-04 | Sanger verification (.ab1 files) | Sequence > Verify with Sanger... |
| SEQ-05 | Mutagenesis primers | primer.mutagenesis (CLI and MCP) |
| PLT-00a | All functions as commands for the CLI and AI agents (MCP) | `lifecraft-cli` |

### Year 1 (2027): replace SnapGene, and get the first real users

The theme: a molecular biologist can do all DNA work in LifeCraft. Real users can install it.

| ID | Function | Workspace | Entry point | Why |
|---|---|---|---|---|
| SEQ-06 | Find common features automatically | Sequence | Sequence > Detect Features | New sequences arrive with no labels. |
| LAB-01 | Lab calculators: molarity, dilution, ligation ratio, cell density | Lab | Tools > Calculators | Scientists do these calculations many times each day. |
| LAB-02 | Buffer and media recipes | Lab | Tools > Recipes | Recipes are now on paper and in many spreadsheets. |
| LAB-03 | Plate map designer (96 and 384 wells) | Lab | Tools > Plate Map | Many experiments start with a plate layout. |
| PLT-01 | Installers and safe updates | All | Help > Check for Updates | Users must install LifeCraft without help. |
| PLT-02 | Command palette (Ctrl+K) | All | Ctrl+K | The user finds each command with the keyboard. |

### Year 2 (2028): the full day at the bench

The theme: the scientist does not need Prism or a spreadsheet for usual lab data.

| ID | Function | Workspace | Entry point | Why |
|---|---|---|---|---|
| SEQ-07 | Multiple sequence alignment | Sequence | Sequence > Align Sequences | Scientists compare variants and clones. |
| SEQ-08 | CRISPR guide design and off-target check | Sequence | Sequence > Design CRISPR Guides | Gene editing is now a usual method. |
| SEQ-09 | Codon optimization | Sequence | Sequence > Optimize Codons | Protein expression needs codons that the host likes. |
| SEQ-11 | Write SnapGene .dna files | Sequence | File > Export | Some partners still use SnapGene. |
| PRO-01 | Protein documents and properties (mass, pI, extinction coefficient) | Protein | Protein workspace | Protein labs need these numbers for each prep. |
| ANA-01 | Data tables and statistics (t-test, ANOVA, nonparametric tests) | Analyze | Analyze workspace | This replaces Prism for usual statistics. |
| ANA-02 | Curve fit (dose-response, Michaelis-Menten, growth) | Analyze | Analyze workspace | These fits are in most papers. |
| ANA-03 | Figures for papers (SVG and PDF) | Analyze | Analyze workspace | The plot must be ready for the journal. |
| ANA-04 | Plate reader import and plate analysis | Analyze | Analyze workspace | Plate readers make most lab data. |
| ANA-05 | qPCR analysis (ΔΔCt, standard curves, melt curves) | Analyze | Analyze workspace | qPCR is in almost all molecular labs. |
| LAB-04 | Lab notebook on the computer of the user | Lab | Lab workspace | Records must link to the files that they describe. |
| LAB-05 | Protocols with steps and timers | Lab | Lab workspace | A protocol must be easy to follow at the bench. |
| LAB-06 | Inventory: plasmids, strains, oligos, freezer boxes, barcodes | Lab | Lab workspace | Labs lose samples and time without an inventory. |
| PLT-03 | Ask LifeCraft: an assistant that uses the same commands | All | Tools > Ask LifeCraft | Many users prefer to say what they want. |

### Year 3 (2029): instruments and structures

The theme: LifeCraft reads the data from the instruments of the lab.

| ID | Function | Workspace | Entry point | Why |
|---|---|---|---|---|
| SEQ-10 | Whole-plasmid sequencing verification (nanopore) | Sequence | Sequence > Verify with NGS | This method replaces Sanger for full plasmids. |
| SEQ-12 | BLAST search (local, or NCBI when the user asks) | Sequence | Sequence > BLAST | Scientists identify unknown sequences. |
| PRO-02 | 3D structure viewer (PDB, mmCIF, predicted structures) | Protein | Protein workspace | Structure explains function. |
| PRO-03 | Domains and motifs | Protein | Protein workspace | Domains tell where to cut or to mutate. |
| ANA-06 | Gel and western blot quantification | Analyze | Analyze workspace | Band intensity is a common measurement. |
| ANA-07 | Flow cytometry (FCS files, gates, compensation) | Analyze | Analyze workspace | This replaces FlowJo, which is expensive. |
| ANA-08 | Survival analysis | Analyze | Analyze workspace | Animal and clinical studies use it. |
| PRC-01 | Bioreactor and fermentation run data | Process | Process workspace | Process teams compare many runs. |
| PRC-02 | Design of experiments (DoE) | Process | Process workspace | DoE finds good conditions with fewer runs. |
| PRC-03 | Liquid handler protocols (Opentrons, worklists) | Process | Process workspace | Robots need exact instructions. |
| PLT-04 | Full function in the web browser | All | Web app | Some users cannot install programs. |
| PLT-05 | Translations of the interface | All | Edit > Preferences | Many labs do not work in English. |

### Year 4 (2030): images, teams and process records

The theme: groups of people use LifeCraft together.

| ID | Function | Workspace | Entry point | Why |
|---|---|---|---|---|
| PRO-04 | Mutation effect and protein design | Protein | Protein workspace | Protein engineers change sequences for a purpose. |
| IMG-01 | Microscope image viewer (OME-TIFF, channels, z-stacks) | Imaging | Imaging workspace | Most biology labs have a microscope. |
| IMG-02 | Cell and colony count | Imaging | Imaging workspace | People count cells and colonies by hand now. |
| PRC-04 | Batch records and process specifications | Process | Process workspace | Manufacturing needs a record of each batch. |
| PRC-05 | Scale-up calculators (kLa, tip speed, oxygen transfer) | Process | Process workspace | Engineers must move a process to larger tanks. |
| LAB-07 | Shared lab library (a server that the lab controls) | Lab | Lab workspace | Teams must share plasmids, samples and records. |
| PLT-06 | Plugin kit for other developers | All | Help > Plugins | Labs can add their own instruments and methods. |

### Year 5 (2031): trusted for regulated work

The theme: LifeCraft is correct, auditable and open to other tools.

| ID | Function | Workspace | Entry point | Why |
|---|---|---|---|---|
| LAB-08 | Audit trail and electronic signatures (21 CFR Part 11 option) | Lab | Lab workspace | Regulated labs must prove who changed what. |
| IMG-03 | Measurements from images to the Analyze workspace | Imaging | Imaging workspace | Image numbers must go into statistics with no copy errors. |
| PLT-07 | Assistant in all workspaces, with a record of each action | All | Tools > Ask LifeCraft | The assistant must do multi-step work and show what it did. |
| PLT-08 | Catalog of plugins | All | Help > Plugins | Users find tested plugins in one place. |

## 6. Entry points in the screen now ("Coming soon")

On 2026-11-09 we added these entry points. Each one shows "Coming soon" and the target year. None
of them does work that it cannot do.

| Place | What the user sees | What happens on a click |
|---|---|---|
| Workspace tabs | Protein, Analyze, Imaging, Lab, Process | The main view shows the purpose of the workspace and its planned functions, with years. |
| Sequence menu | Detect Features, Align Sequences, Design CRISPR Guides, Optimize Codons, Verify with NGS, BLAST. Each has a "Soon" mark. | A window tells what the function will do and the target year. |
| Tools menu (new) | Calculators, Recipes, Plate Map, Ask LifeCraft, each with "Soon" | The same window. |
| Start page | "Coming next": the Year 1 functions | The same window. |
| Help > Roadmap | All functions, by year and by workspace, with status | The user can filter by workspace. |
| Command `app.roadmap` | The list, as data (CLI and MCP) | An agent can tell a user if LifeCraft can do a task. |

Notes about the entry points:

- The five new workspaces do not show the panels of the Sequence workspace. Rule 4: panels show
  work, not plans.
- The third menu has the name "Sequence" in all workspaces. A workspace gets its own menu when it
  has a function that works.
- "Tools > Ask LifeCraft" opens PLT-03 (2028). PLT-07 (2031) extends the same entry point.

We did not add entry points for these functions:

- File > Export (SEQ-11), Help > Check for Updates (PLT-01) and Help > Plugins (PLT-06, PLT-08).
  These items look like normal menu items. A "Coming soon" mark there confuses the user.
- The command palette (PLT-02) and translations (PLT-05). They have no single place in the screen.

## 7. How we measure success

| Year | Measure | Target |
|---|---|---|
| 2027 | Labs that use LifeCraft each week for DNA work | 50 labs |
| 2028 | Users who did not open SnapGene or Prism in the last 30 days | 60 % of weekly users |
| 2029 | Instrument file types that LifeCraft reads | 20 |
| 2030 | Labs with a shared library | 25 labs |
| 2031 | Regulated sites that use the audit trail | 5 sites |

Each year also has a quality target: zero wrong scientific results that a test could find.

## 8. Risks

| Risk | Effect | What we do |
|---|---|---|
| We build too much and finish too little. | Many workspaces that are half done. | We finish one workspace before we start the next. Rule 1 in section 4.2 limits the tabs. |
| No real scientist tests LifeCraft. | We build functions that nobody needs. | In 2027 we find at least five labs that test each release. |
| A data source has a bad license. | We cannot publish LifeCraft. | We examine each license before we use the data (for example, the enzyme data). |
| Regulated work needs validation documents. | Regulated labs cannot use LifeCraft. | We start the validation documents in 2030, one year before LAB-08. |
| Instrument file formats are closed. | LifeCraft cannot read some instruments. | We start with open export formats (CSV, FCS, OME-TIFF). |
