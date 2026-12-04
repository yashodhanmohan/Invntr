//! The five-year roadmap as data (`docs/roadmap-5-year.md` §5 and §6). The UI draws its "Coming
//! soon" entry points, the start page and Help > Roadmap from this table, and `app.roadmap` gives
//! it to agents, so an agent can tell a user whether LifeCraft can do a task today. When the doc
//! and this table differ, the table is correct.

use serde::Serialize;
use serde_json::{Value as J, json};

use crate::args::{text, whole};
use crate::commands::{CommandSpec, always, bad};
use crate::{Result, Session, cmd};

/// Where a function lives: one of the six workspace tabs, or all of them (the platform)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Workspace {
    Sequence,
    Protein,
    Analyze,
    Imaging,
    Lab,
    Process,
    All,
}

impl Workspace {
    pub const ALL: [Workspace; 7] =
        [Workspace::Sequence, Workspace::Protein, Workspace::Analyze, Workspace::Imaging, Workspace::Lab, Workspace::Process, Workspace::All];

    pub fn name(self) -> &'static str {
        match self {
            Workspace::Sequence => "Sequence",
            Workspace::Protein => "Protein",
            Workspace::Analyze => "Analyze",
            Workspace::Imaging => "Imaging",
            Workspace::Lab => "Lab",
            Workspace::Process => "Process",
            Workspace::All => "All",
        }
    }

    /// A name, case-insensitive
    pub fn parse(s: &str) -> Option<Workspace> {
        Workspace::ALL.into_iter().find(|w| w.name().eq_ignore_ascii_case(s.trim()))
    }

    /// One sentence on what the workspace is for: its main view and documents (§4.3)
    pub fn purpose(self) -> &'static str {
        match self {
            Workspace::Sequence => "Design DNA and plasmids on a map and in the sequence, from GenBank, FASTA, SnapGene and .ab1 files.",
            Workspace::Protein => "Look at a protein as a 3D structure or a domain map beside its sequence, from FASTA, PDB and mmCIF files.",
            Workspace::Analyze => "Plot lab data beside its data table, from CSV, plate reader, qPCR and FCS files.",
            Workspace::Imaging => "Look at microscope images and measure them, from OME-TIFF, TIFF and PNG files.",
            Workspace::Lab => "Keep the lab notebook and the inventory of samples, with their details, links and locations.",
            Workspace::Process => "Compare bioreactor runs on trend plots and run tables, from CSV, OPC-UA exports and batch records.",
            Workspace::All => "Functions that every workspace uses.",
        }
    }
}

/// Done: LifeCraft has it. Coming soon: it has an entry point in the screen that tells the plan.
/// Planned: no entry point yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Done,
    ComingSoon,
    Planned,
}

impl Status {
    pub const ALL: [Status; 3] = [Status::Done, Status::ComingSoon, Status::Planned];

    /// The JSON word (`coming_soon`)
    pub fn key(self) -> &'static str {
        match self {
            Status::Done => "done",
            Status::ComingSoon => "coming_soon",
            Status::Planned => "planned",
        }
    }

    /// The word people read (`Coming soon`)
    pub fn label(self) -> &'static str {
        match self {
            Status::Done => "Done",
            Status::ComingSoon => "Coming soon",
            Status::Planned => "Planned",
        }
    }

    pub fn parse(s: &str) -> Option<Status> {
        let s = s.trim().replace([' ', '-'], "_");
        Status::ALL.into_iter().find(|st| st.key().eq_ignore_ascii_case(&s))
    }
}

/// One function of the roadmap
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Item {
    /// Stable id (`SEQ-01`)
    pub id: &'static str,
    pub title: &'static str,
    pub workspace: Workspace,
    /// The target year; for done functions, the year they shipped
    pub year: u16,
    /// Where it lives in the screen (`Sequence > Clone...`)
    pub entry_point: &'static str,
    pub why: &'static str,
    pub status: Status,
}

impl Item {
    pub fn to_json(&self) -> J {
        json!({
            "id": self.id, "title": self.title, "workspace": self.workspace.name(), "year": self.year,
            "entry_point": self.entry_point, "why": self.why, "status": self.status.key(),
        })
    }
}

/// The year the done functions shipped (S1 and S2)
pub const NOW: u16 = 2026;

const fn item(id: &'static str, title: &'static str, workspace: Workspace, year: u16, entry_point: &'static str, why: &'static str, status: Status) -> Item {
    Item { id, title, workspace, year, entry_point, why, status }
}

use Status::{ComingSoon as Soon, Done, Planned};
use Workspace::{All, Analyze, Imaging, Lab, Process, Protein, Sequence};

/// Every function: what ships now (S1 to S4), then §5 year by year in the doc's order
pub static ITEMS: &[Item] = &[
    // Done: S1 Sequence, S2 Primers and PCR, S3 Cloning, S4 Sanger, then SEQ-05 (UC-LIFE-04)
    item("SEQ-00a", "Open and save GenBank, FASTA and SnapGene files", Sequence, NOW, "File > Open...", "Labs keep their sequences in these formats.", Done),
    item("SEQ-00b", "Plasmid map (circular and linear)", Sequence, NOW, "Map panel", "A map shows the whole construct at a glance.", Done),
    item("SEQ-00c", "Sequence view with translations", Sequence, NOW, "Windows > Sequence", "Scientists read and select the bases.", Done),
    item("SEQ-00d", "Restriction enzymes and cut sites", Sequence, NOW, "Windows > Enzymes", "Each cloning plan starts with the cut sites.", Done),
    item("SEQ-00e", "Open reading frames", Sequence, NOW, "Sequence > Show ORFs", "ORFs show where the proteins are.", Done),
    item("SEQ-00f", "Find DNA and protein sequences", Sequence, NOW, "Edit > Find...", "Scientists find motifs, sites and peptides.", Done),
    item("SEQ-00g", "Edit bases and features, with undo", Sequence, NOW, "Windows > Features", "Each construct changes many times.", Done),
    item(
        "PLT-00a",
        "Commands for the CLI and AI agents (MCP)",
        All,
        NOW,
        "lifecraft-cli and MCP",
        "Scripts and agents use the same functions as the menus.",
        Done,
    ),
    item("SEQ-00h", "Primer design and Tm", Sequence, NOW, "Sequence > Design Primers...", "Each PCR needs a good pair of primers.", Done),
    item("SEQ-00i", "PCR simulation", Sequence, NOW, "Sequence > Run PCR...", "The product must be correct before the bench work.", Done),
    item(
        "SEQ-01",
        "Cloning simulation: restriction and ligation, Gibson, Golden Gate",
        Sequence,
        NOW,
        "Sequence > Clone...",
        "This is the main reason that labs pay for SnapGene.",
        Done,
    ),
    item("SEQ-02", "Virtual agarose gel", Sequence, NOW, "Sequence > Simulate Gel...", "Scientists examine each digest and each PCR on a gel.", Done),
    item("SEQ-03", "Construct history", Sequence, NOW, "Windows > History", "Each new plasmid must show how it was made.", Done),
    item(
        "SEQ-04",
        "Sanger verification (.ab1 files)",
        Sequence,
        NOW,
        "Sequence > Verify with Sanger...",
        "Scientists must prove that each clone is correct.",
        Done,
    ),
    item("SEQ-05", "Mutagenesis primers", Sequence, NOW, "primer.mutagenesis (CLI and MCP)", "Point mutations are a daily task.", Done),
    // Year 1 (2027)
    item("SEQ-06", "Find common features automatically", Sequence, 2027, "Sequence > Detect Features", "New sequences arrive with no labels.", Soon),
    item(
        "LAB-01",
        "Lab calculators: molarity, dilution, ligation ratio, cell density",
        Lab,
        2027,
        "Tools > Calculators",
        "Scientists do these calculations many times each day.",
        Soon,
    ),
    item("LAB-02", "Buffer and media recipes", Lab, 2027, "Tools > Recipes", "Recipes are now on paper and in many spreadsheets.", Soon),
    item("LAB-03", "Plate map designer (96 and 384 wells)", Lab, 2027, "Tools > Plate Map", "Many experiments start with a plate layout.", Soon),
    item("PLT-01", "Installers and safe updates", All, 2027, "Help > Check for Updates", "Users must install LifeCraft without help.", Planned),
    item("PLT-02", "Command palette (Ctrl+K)", All, 2027, "Ctrl+K", "The user finds each command with the keyboard.", Planned),
    // Year 2 (2028)
    item("SEQ-07", "Multiple sequence alignment", Sequence, 2028, "Sequence > Align Sequences", "Scientists compare variants and clones.", Soon),
    item("SEQ-08", "CRISPR guide design and off-target check", Sequence, 2028, "Sequence > Design CRISPR Guides", "Gene editing is now a usual method.", Soon),
    item("SEQ-09", "Codon optimization", Sequence, 2028, "Sequence > Optimize Codons", "Protein expression needs codons that the host likes.", Soon),
    item("SEQ-11", "Write SnapGene .dna files", Sequence, 2028, "File > Export", "Some partners still use SnapGene.", Planned),
    item(
        "PRO-01",
        "Protein documents and properties (mass, pI, extinction coefficient)",
        Protein,
        2028,
        "Protein workspace",
        "Protein labs need these numbers for each prep.",
        Planned,
    ),
    item(
        "ANA-01",
        "Data tables and statistics (t-test, ANOVA, nonparametric tests)",
        Analyze,
        2028,
        "Analyze workspace",
        "This replaces Prism for usual statistics.",
        Planned,
    ),
    item("ANA-02", "Curve fit (dose-response, Michaelis-Menten, growth)", Analyze, 2028, "Analyze workspace", "These fits are in most papers.", Planned),
    item("ANA-03", "Figures for papers (SVG and PDF)", Analyze, 2028, "Analyze workspace", "The plot must be ready for the journal.", Planned),
    item("ANA-04", "Plate reader import and plate analysis", Analyze, 2028, "Analyze workspace", "Plate readers make most lab data.", Planned),
    item("ANA-05", "qPCR analysis (ΔΔCt, standard curves, melt curves)", Analyze, 2028, "Analyze workspace", "qPCR is in almost all molecular labs.", Planned),
    item("LAB-04", "Lab notebook on the computer of the user", Lab, 2028, "Lab workspace", "Records must link to the files that they describe.", Planned),
    item("LAB-05", "Protocols with steps and timers", Lab, 2028, "Lab workspace", "A protocol must be easy to follow at the bench.", Planned),
    item(
        "LAB-06",
        "Inventory: plasmids, strains, oligos, freezer boxes, barcodes",
        Lab,
        2028,
        "Lab workspace",
        "Labs lose samples and time without an inventory.",
        Planned,
    ),
    item(
        "PLT-03",
        "Ask LifeCraft: an assistant that uses the same commands",
        All,
        2028,
        "Tools > Ask LifeCraft",
        "Many users prefer to say what they want.",
        Soon,
    ),
    // Year 3 (2029)
    item(
        "SEQ-10",
        "Whole-plasmid sequencing verification (nanopore)",
        Sequence,
        2029,
        "Sequence > Verify with NGS",
        "This method replaces Sanger for full plasmids.",
        Soon,
    ),
    item("SEQ-12", "BLAST search (local, or NCBI when the user asks)", Sequence, 2029, "Sequence > BLAST", "Scientists identify unknown sequences.", Soon),
    item("PRO-02", "3D structure viewer (PDB, mmCIF, predicted structures)", Protein, 2029, "Protein workspace", "Structure explains function.", Planned),
    item("PRO-03", "Domains and motifs", Protein, 2029, "Protein workspace", "Domains tell where to cut or to mutate.", Planned),
    item("ANA-06", "Gel and western blot quantification", Analyze, 2029, "Analyze workspace", "Band intensity is a common measurement.", Planned),
    item("ANA-07", "Flow cytometry (FCS files, gates, compensation)", Analyze, 2029, "Analyze workspace", "This replaces FlowJo, which is expensive.", Planned),
    item("ANA-08", "Survival analysis", Analyze, 2029, "Analyze workspace", "Animal and clinical studies use it.", Planned),
    item("PRC-01", "Bioreactor and fermentation run data", Process, 2029, "Process workspace", "Process teams compare many runs.", Planned),
    item("PRC-02", "Design of experiments (DoE)", Process, 2029, "Process workspace", "DoE finds good conditions with fewer runs.", Planned),
    item("PRC-03", "Liquid handler protocols (Opentrons, worklists)", Process, 2029, "Process workspace", "Robots need exact instructions.", Planned),
    item("PLT-04", "Full function in the web browser", All, 2029, "Web app", "Some users cannot install programs.", Planned),
    item("PLT-05", "Translations of the interface", All, 2029, "Edit > Preferences", "Many labs do not work in English.", Planned),
    // Year 4 (2030)
    item("PRO-04", "Mutation effect and protein design", Protein, 2030, "Protein workspace", "Protein engineers change sequences for a purpose.", Planned),
    item(
        "IMG-01",
        "Microscope image viewer (OME-TIFF, channels, z-stacks)",
        Imaging,
        2030,
        "Imaging workspace",
        "Most biology labs have a microscope.",
        Planned,
    ),
    item("IMG-02", "Cell and colony count", Imaging, 2030, "Imaging workspace", "People count cells and colonies by hand now.", Planned),
    item("PRC-04", "Batch records and process specifications", Process, 2030, "Process workspace", "Manufacturing needs a record of each batch.", Planned),
    item(
        "PRC-05",
        "Scale-up calculators (kLa, tip speed, oxygen transfer)",
        Process,
        2030,
        "Process workspace",
        "Engineers must move a process to larger tanks.",
        Planned,
    ),
    item(
        "LAB-07",
        "Shared lab library (a server that the lab controls)",
        Lab,
        2030,
        "Lab workspace",
        "Teams must share plasmids, samples and records.",
        Planned,
    ),
    item("PLT-06", "Plugin kit for other developers", All, 2030, "Help > Plugins", "Labs can add their own instruments and methods.", Planned),
    // Year 5 (2031)
    item(
        "LAB-08",
        "Audit trail and electronic signatures (21 CFR Part 11 option)",
        Lab,
        2031,
        "Lab workspace",
        "Regulated labs must prove who changed what.",
        Planned,
    ),
    item(
        "IMG-03",
        "Measurements from images to the Analyze workspace",
        Imaging,
        2031,
        "Imaging workspace",
        "Image numbers must go into statistics with no copy errors.",
        Planned,
    ),
    item(
        "PLT-07",
        "Assistant in all workspaces, with a record of each action",
        All,
        2031,
        "Tools > Ask LifeCraft",
        "The assistant must do multi-step work and show what it did.",
        Planned,
    ),
    item("PLT-08", "Catalog of plugins", All, 2031, "Help > Plugins", "Users find tested plugins in one place.", Planned),
];

pub fn items() -> &'static [Item] {
    ITEMS
}

pub fn find(id: &str) -> Option<&'static Item> {
    ITEMS.iter().find(|i| i.id == id)
}

/// The rows that match every filter given
pub fn filter(workspace: Option<Workspace>, year: Option<u16>, status: Option<Status>) -> Vec<&'static Item> {
    ITEMS
        .iter()
        .filter(|i| workspace.is_none_or(|w| i.workspace == w))
        .filter(|i| year.is_none_or(|y| i.year == y))
        .filter(|i| status.is_none_or(|s| i.status == s))
        .collect()
}

/// The years with rows, oldest first
pub fn years() -> Vec<u16> {
    let mut v: Vec<u16> = ITEMS.iter().map(|i| i.year).collect();
    v.sort_unstable();
    v.dedup();
    v
}

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![cmd!(
        "app.roadmap",
        "Roadmap",
        [],
        None,
        "{workspace?: Sequence|Protein|Analyze|Imaging|Lab|Process|All, year?: 2026..2031, status?: done|coming_soon|planned} → {count, items: [{id, title, workspace, year, entry_point, why, status}]}. What LifeCraft does now (done) and plans to do, with target years",
        always,
        roadmap
    )]
}

fn roadmap(_: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "app.roadmap";
    let workspace = match text(CMD, p, "workspace")? {
        None => None,
        Some(w) => Some(
            Workspace::parse(w)
                .ok_or_else(|| bad(CMD, format!("`workspace` must be one of Sequence, Protein, Analyze, Imaging, Lab, Process or All, not {w:?}")))?,
        ),
    };
    let status = match text(CMD, p, "status")? {
        None => None,
        Some(s) => Some(Status::parse(s).ok_or_else(|| bad(CMD, format!("`status` must be done, coming_soon or planned, not {s:?}")))?),
    };
    let year = whole(CMD, p, "year")?.map(|y| u16::try_from(y).map_err(|_| bad(CMD, format!("`year` {y} is not a year")))).transpose()?;
    let list: Vec<J> = filter(workspace, year, status).iter().map(|i| i.to_json()).collect();
    Ok(json!({"count": list.len(), "items": list}))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = include_str!("../../../docs/life/roadmap-5-year.md");

    /// The §6 entry points: the Sequence menu, the Tools menu
    const COMING_SOON: [&str; 10] = ["SEQ-06", "SEQ-07", "SEQ-08", "SEQ-09", "SEQ-10", "SEQ-12", "LAB-01", "LAB-02", "LAB-03", "PLT-03"];

    /// `| SEQ-01 | ... |` rows of §5, with the year of the `### Year N (YYYY)` heading above
    fn doc_rows() -> Vec<(u16, Vec<String>)> {
        let mut year = 0u16;
        let mut rows = Vec::new();
        for line in DOC.lines() {
            if let Some(rest) = line.strip_prefix("### Year ") {
                year = rest.split('(').nth(1).and_then(|s| s.get(..4)).and_then(|s| s.parse().ok()).unwrap();
                continue;
            }
            let cells: Vec<String> = line.trim().trim_matches('|').split('|').map(|c| c.trim().to_string()).collect();
            let id = cells.first().map(String::as_str).unwrap_or("");
            let b = id.as_bytes();
            let is_id = b.len() == 6 && b[..3].iter().all(u8::is_ascii_uppercase) && b[3] == b'-' && b[4..].iter().all(u8::is_ascii_digit);
            if line.starts_with('|') && is_id {
                rows.push((year, cells));
            }
        }
        rows
    }

    #[test]
    fn ids_are_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for i in items() {
            assert!(seen.insert(i.id), "duplicate id {}", i.id);
        }
    }

    #[test]
    fn every_doc_row_is_in_the_table_word_for_word() {
        let rows = doc_rows();
        assert!(rows.len() >= 48, "the doc has its §5 tables: {}", rows.len());
        for (year, cells) in &rows {
            // The "Done (2026)" table has three columns: ID, function, entry point
            if let [id, title, entry] = cells.as_slice() {
                let Some(i) = find(id) else { panic!("{id} is in the doc but not in the table") };
                assert_eq!((i.title, i.entry_point, i.status), (title.as_str(), entry.as_str(), Status::Done), "{id}");
                continue;
            }
            let [id, title, workspace, entry, why] = cells.as_slice() else { panic!("{cells:?} has five cells") };
            let Some(i) = find(id) else { panic!("{id} is in the doc but not in the table") };
            assert_eq!(
                (i.title, i.workspace.name(), i.entry_point, i.why, i.year),
                (title.as_str(), workspace.as_str(), entry.as_str(), why.as_str(), *year),
                "{id}"
            );
        }
        for i in items().iter().filter(|i| i.status != Status::Done) {
            assert!(rows.iter().any(|(_, c)| c[0] == i.id), "{} is planned but not in the doc", i.id);
        }
    }

    #[test]
    fn coming_soon_is_section_6_and_each_has_an_entry_point() {
        let mut soon: Vec<&str> = filter(None, None, Some(Status::ComingSoon)).iter().map(|i| i.id).collect();
        soon.sort_unstable();
        let mut want = COMING_SOON;
        want.sort_unstable();
        assert_eq!(soon, want);
        for i in items().iter().filter(|i| i.status == Status::ComingSoon) {
            assert!(!i.entry_point.is_empty() && (i.entry_point.starts_with("Sequence > ") || i.entry_point.starts_with("Tools > ")), "{}", i.id);
            assert!(i.year > NOW);
        }
        for i in items().iter().filter(|i| i.status == Status::Done) {
            assert_eq!(i.year, NOW);
            assert!(!i.entry_point.is_empty());
        }
    }

    #[test]
    fn the_command_filters() {
        let mut s = Session::new();
        let all = crate::execute(&mut s, "app.roadmap", &J::Null).unwrap();
        assert_eq!(all["count"], items().len());
        let protein = crate::execute(&mut s, "app.roadmap", &json!({"workspace": "protein"})).unwrap();
        let ids: Vec<&str> = protein["items"].as_array().unwrap().iter().filter_map(|i| i["id"].as_str()).collect();
        assert_eq!(ids, ["PRO-01", "PRO-02", "PRO-03", "PRO-04"]);
        let y1 = crate::execute(&mut s, "app.roadmap", &json!({"year": 2027, "status": "coming_soon"})).unwrap();
        let ids: Vec<&str> = y1["items"].as_array().unwrap().iter().filter_map(|i| i["id"].as_str()).collect();
        assert_eq!(ids, ["SEQ-06", "LAB-01", "LAB-02", "LAB-03"]);
        assert_eq!(y1["items"][0]["entry_point"], "Sequence > Detect Features");
        let seq05 = find("SEQ-05").unwrap();
        assert_eq!((seq05.status, seq05.entry_point), (Status::Done, "primer.mutagenesis (CLI and MCP)"));
        assert!(crate::find("primer.mutagenesis").is_some(), "the entry point is a real command");
        let done = crate::execute(&mut s, "app.roadmap", &json!({"status": "done"})).unwrap();
        assert!(done["items"].as_array().unwrap().iter().all(|i| i["status"] == "done" && i["year"] == NOW));
        assert!(done["count"].as_u64().unwrap() >= 10);
        let none = crate::execute(&mut s, "app.roadmap", &json!({"workspace": "Imaging", "year": 2028})).unwrap();
        assert_eq!(none["count"], 0);
        for bad in [json!({"workspace": "Kitchen"}), json!({"status": "soonish"}), json!({"year": -1}), json!({"year": 99999}), json!({"workspace": 3})] {
            assert!(crate::execute(&mut s, "app.roadmap", &bad).is_err(), "{bad}");
        }
    }
}
