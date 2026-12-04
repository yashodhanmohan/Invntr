//! Restriction enzymes: which ones the document shows, where they cut, and the enzymes a session
//! defines itself.
//!
//! **A custom enzyme belongs to the session, not to a file.** `enzyme.define` adds it to
//! [`Session::custom_enzymes`], and every command that names an enzyme reads
//! [`Session::enzyme_table`], which is the built-in table followed by the custom ones. Nothing
//! writes a custom enzyme into a document: a GenBank file holds no enzyme table, and a history
//! step names the enzyme that cut, so a digest step of a custom enzyme also records its site
//! (`site="..."`) and a reader of the file can see what was cut without the session that defined
//! it. The run log (`INVNTR_RUN_DIR`) records the `enzyme.define` call itself, so a replay of a
//! run defines the enzyme again before it is used.

use bench_bio::{CUSTOM_NAME_LEN, CUSTOM_SITE_LEN, Enzyme, EnzymeFilter, choose_in, find_sites_in, index_of_in, parse_custom};
use bench_core::Strand;
use serde_json::{Value as J, json};

use crate::args::text;
use crate::commands::{CommandSpec, always, bad};
use crate::digest_cmds::unknown_enzymes;
use crate::document::Document;
use crate::session::MAX_CUSTOM_ENZYMES;
use crate::{Result, Session, cmd};

/// Most names `enzyme.choose {filter: "names"}` takes
const MAX_NAMES: usize = 10_000;
/// The longest `site` text `enzyme.define` reads, before it is parsed: the cap on the question,
/// which [`CUSTOM_SITE_LEN`] then holds the site itself to
const MAX_SITE_TEXT: usize = 100;

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "enzyme.choose",
            "Choose enzymes",
            [],
            None,
            "{doc?, filter: \"unique\"|\"two\"|\"commercial\"|\"names\", names?: [name]} → {filter, enzymes: [name]}. Names in any case, each kept once, by its name in the table; an empty list is an error; a name the table does not hold is an error that names it (enzyme.list shows every name)",
            always,
            choose_cmd
        ),
        cmd!(
            "enzyme.list",
            "List enzymes",
            [],
            None,
            "{} → {count, custom_count, enzymes: [{name, site, commercial, custom}]}: every enzyme this session can use, in table order: LifeCraft's built-in table (type II restriction enzymes from REBASE via Biopython) and then the enzymes enzyme.define added (`custom` true, `commercial` false). `site` is the recognition sequence. Needs no document",
            always,
            list
        ),
        cmd!(
            "enzyme.define",
            "Define an enzyme",
            [],
            None,
            "{name, site} → {name, site, cut_after_base_in_site, cut_after_base_in_site_bottom, overhang: {kind, length, bases?}, custom: true, commercial: false, custom_count}. Defines an enzyme for this session only (a rare cutter, a homing endonuclease, a lab's own site); it is then known to enzyme.list, enzyme.choose, enzyme.sites, digest.* and clone.*. `name` is 1 to 40 characters of letters, digits, \"-\", \"_\" and \".\"; a name a built-in or another custom enzyme already has, whatever its case, is an error. `site` is 4 to 40 IUPAC letters with the cuts written into it, the notation of LifeCraft's own table: \"G^AATTC\" cuts the top strand at ^ and the bottom strand at the mirror position (a palindrome), \"G^AATT_C\" marks both cuts (top at ^, bottom at _, both counted along the top strand), \"GGTCTC(1/5)\" counts both cuts from the 3' end of the site (Type IIS). A 3' overhang needs both cuts marked, so I-SceI is {name: \"I-SceI\", site: \"TAGGG_ATAA^CAGGGTAAT\"}: the top strand is cut after base 9 and the bottom strand after base 5, which leaves a 4-base 3' overhang. Needs no document; the enzyme lives for the session (the run log records this call, so a replay defines it again)",
            always,
            define
        ),
        cmd!(
            "enzyme.undefine",
            "Undefine an enzyme",
            [],
            None,
            "{name} → {name, custom_count}. Removes an enzyme enzyme.define added, in any case. A name no custom enzyme has is an error, and so is the name of a built-in enzyme (the built-in table cannot be changed). An enzyme a document has chosen (enzyme.choose) is refused and the error names the document: change the choice first, so no document quietly stops showing its sites. Needs no document",
            always,
            undefine
        ),
        cmd!(
            "enzyme.sites",
            "Cut sites",
            [],
            None,
            "{doc?} → [{enzyme, cut_after_base, cut_after_base_bottom, strand, site_start}]: the chosen enzymes' sites. The cut is between base N and N+1 (0 = before base 1, at the origin of a circle); site_start is 1-based",
            always,
            sites
        ),
    ]
}

pub(crate) fn filter_json(f: &EnzymeFilter) -> J {
    match f {
        EnzymeFilter::Unique => json!("unique"),
        EnzymeFilter::TwoCutters => json!("two"),
        EnzymeFilter::Commercial => json!("commercial"),
        EnzymeFilter::Names(n) => json!({"names": n}),
    }
}

fn chosen(table: &[Enzyme], d: &Document) -> Vec<usize> {
    choose_in(table, &d.record.seq, d.record.topology, &d.enzymes)
}

fn choose_cmd(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "enzyme.choose";
    s.doc_id(p)?;
    let filter = match text(CMD, p, "filter")? {
        Some("unique") => EnzymeFilter::Unique,
        Some("two") => EnzymeFilter::TwoCutters,
        Some("commercial") => EnzymeFilter::Commercial,
        Some("names") => {
            let list = p.get("names").and_then(J::as_array).ok_or_else(|| bad(CMD, "`names` (a list of enzyme names) is required with filter \"names\""))?;
            if list.is_empty() {
                return Err(bad(CMD, "`names` must not be empty: name at least one enzyme (enzyme.list shows every name)"));
            }
            if list.len() > MAX_NAMES {
                return Err(bad(CMD, format!("at most {MAX_NAMES} names")));
            }
            let names = list
                .iter()
                .map(|n| n.as_str().map(str::to_string).ok_or_else(|| bad(CMD, format!("enzyme names are strings, not {n}"))))
                .collect::<Result<Vec<_>>>()?;
            // every name is checked before the document changes: an unknown one is an error that
            // names it, never a shorter list. A custom enzyme counts as known (ruling S5-R1 keeps
            // the refusal; this is what widens what "known" means).
            let table = s.enzyme_table();
            let unknown: Vec<&str> = names.iter().map(String::as_str).filter(|n| index_of_in(&table, n).is_none()).collect();
            if !unknown.is_empty() {
                return Err(unknown_enzymes(CMD, s.custom_enzymes.len(), &unknown));
            }
            // each enzyme once, by its name in the table, in the order first asked for
            let mut known: Vec<String> = Vec::with_capacity(names.len());
            for n in &names {
                let name = index_of_in(&table, n).and_then(|i| table.get(i)).map_or_else(|| n.clone(), |e| e.name.clone());
                if !known.contains(&name) {
                    known.push(name);
                }
            }
            EnzymeFilter::Names(known)
        }
        Some(f) => return Err(bad(CMD, format!("`filter` must be \"unique\", \"two\", \"commercial\" or \"names\", not {f:?}"))),
        None => return Err(bad(CMD, "`filter` is required")),
    };
    let table = s.enzyme_table().into_owned();
    let d = s.doc_mut(p)?;
    d.enzymes = filter;
    let names: Vec<&str> = chosen(&table, d).into_iter().filter_map(|i| table.get(i).map(|e| e.name.as_str())).collect();
    Ok(json!({"filter": filter_json(&d.enzymes), "enzymes": names}))
}

fn sites(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "enzyme.sites";
    let table = s.enzyme_table();
    let d = s.doc(p)?;
    let which = chosen(&table, d);
    let found = find_sites_in(&table, &d.record.seq, d.record.topology, &which).map_err(|e| bad(CMD, e.to_string()))?;
    Ok(J::Array(
        found
            .iter()
            .map(|c| {
                json!({
                    "enzyme": table.get(c.enzyme).map(|e| e.name.as_str()),
                    "cut_after_base": c.cut_top,
                    "cut_after_base_bottom": c.cut_bottom,
                    "strand": if c.strand == Strand::Forward { "+" } else { "-" },
                    "site_start": c.site_start.saturating_add(1),
                })
            })
            .collect(),
    ))
}

fn list(s: &mut Session, _: &J) -> Result<J> {
    let table = s.enzyme_table();
    let rows: Vec<J> =
        table.iter().map(|e| json!({"name": e.name, "site": String::from_utf8_lossy(&e.site), "commercial": e.commercial, "custom": e.custom})).collect();
    Ok(json!({"count": rows.len(), "custom_count": s.custom_enzymes.len(), "enzymes": rows}))
}

/// One custom enzyme as a result shows it: its site, its two cuts counted along the top strand of
/// the site, and the overhang it leaves, which is the thing a researcher checks first
fn custom_json(e: &Enzyme, custom_count: usize) -> J {
    let span = i64::from(e.cut_bottom) - i64::from(e.cut_top);
    let (kind, length) = match span {
        0 => ("blunt", 0),
        v if v > 0 => ("five_prime", v.unsigned_abs()),
        _ => ("three_prime", span.unsigned_abs()),
    };
    // the bases of the overhang only exist on a molecule, not on the enzyme: the site's own letters
    // are shown when the whole overhang lies inside the site, which is every ordinary enzyme
    let (lo, hi) = (e.cut_top.min(e.cut_bottom), e.cut_top.max(e.cut_bottom));
    let bases = usize::try_from(lo).ok().zip(usize::try_from(hi).ok()).and_then(|(lo, hi)| e.site.get(lo..hi)).map(|b| String::from_utf8_lossy(b).to_string());
    json!({
        "name": e.name,
        "site": String::from_utf8_lossy(&e.site),
        "cut_after_base_in_site": e.cut_top,
        "cut_after_base_in_site_bottom": e.cut_bottom,
        "overhang": {"kind": kind, "length": length, "bases": bases},
        "custom": true,
        "commercial": false,
        "custom_count": custom_count,
    })
}

fn define(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "enzyme.define";
    let name = text(CMD, p, "name")?.ok_or_else(|| bad(CMD, "`name` (what to call the enzyme) is required"))?;
    let site = text(CMD, p, "site")?.ok_or_else(|| bad(CMD, "`site` (the recognition sequence, with the cuts marked) is required"))?;
    if name.chars().count() > *CUSTOM_NAME_LEN.end() {
        return Err(bad(CMD, format!("`name` is {} characters; at most {}", name.chars().count(), CUSTOM_NAME_LEN.end())));
    }
    if site.chars().count() > MAX_SITE_TEXT {
        return Err(bad(
            CMD,
            format!("`site` is {} characters; a site is {} to {} bases", site.chars().count(), CUSTOM_SITE_LEN.start(), CUSTOM_SITE_LEN.end()),
        ));
    }
    if s.custom_enzymes.len() >= MAX_CUSTOM_ENZYMES {
        return Err(bad(CMD, format!("this session has defined {MAX_CUSTOM_ENZYMES} enzymes, which is the most; enzyme.undefine removes one")));
    }
    let enzyme = parse_custom(name, site).map_err(|e| bad(CMD, e.to_string()))?;
    // a name that already means another enzyme would make every later answer ambiguous, so it is
    // refused and the error says which enzyme holds it
    if let Some(held) = index_of_in(&s.enzyme_table(), &enzyme.name).and_then(|i| s.enzyme_table().get(i).cloned()) {
        let whose = if held.custom { "this session already defined" } else { "LifeCraft's built-in table already holds" };
        return Err(bad(
            CMD,
            format!(
                "{whose} {} ({}); choose another name{}",
                held.name,
                String::from_utf8_lossy(&held.site),
                if held.custom { ", or remove it with enzyme.undefine" } else { "" }
            ),
        ));
    }
    s.custom_enzymes.push(enzyme.clone());
    s.log(format!("Enzyme {} defined: {}", enzyme.name, String::from_utf8_lossy(&enzyme.site)));
    Ok(custom_json(&enzyme, s.custom_enzymes.len()))
}

fn undefine(s: &mut Session, p: &J) -> Result<J> {
    const CMD: &str = "enzyme.undefine";
    let name = text(CMD, p, "name")?.ok_or_else(|| bad(CMD, "`name` (the enzyme to remove) is required"))?;
    let Some(at) = s.custom_enzymes.iter().position(|e| e.name.eq_ignore_ascii_case(name)) else {
        // a built-in name is a different mistake from a name nobody knows, and it is worth saying
        if bench_bio::index_of(name).is_some() {
            return Err(bad(
                CMD,
                format!("{name} is in LifeCraft's built-in table, which cannot be changed; only an enzyme enzyme.define added can be removed"),
            ));
        }
        return Err(unknown_custom(CMD, s, name));
    };
    // a document still showing this enzyme's sites would quietly stop showing them
    let held = s.custom_enzymes.get(at).map(|e| e.name.clone()).unwrap_or_default();
    let chose: Vec<u32> = s
        .docs
        .iter()
        .filter(|d| matches!(&d.enzymes, EnzymeFilter::Names(names) if names.iter().any(|n| n.eq_ignore_ascii_case(&held))))
        .map(|d| d.id.0)
        .collect();
    if let Some(first) = chose.first() {
        return Err(bad(
            CMD,
            format!(
                "document {first} has chosen {held}{}; change the choice with enzyme.choose first, so no document quietly stops showing its sites",
                if chose.len() > 1 { format!(" (and {} more)", chose.len().saturating_sub(1)) } else { String::new() }
            ),
        ));
    }
    if at < s.custom_enzymes.len() {
        s.custom_enzymes.remove(at);
    }
    s.log(format!("Enzyme {held} removed"));
    Ok(json!({"name": held, "custom_count": s.custom_enzymes.len()}))
}

/// The error for a custom name nobody defined: it names the custom enzymes there are, because the
/// built-in table is 600 rows and the custom list is the short one the caller made itself
fn unknown_custom(cmd: &str, s: &Session, name: &str) -> crate::EngineError {
    let quoted: String = name.chars().take(*CUSTOM_NAME_LEN.end()).collect();
    let defined: Vec<&str> = s.custom_enzymes.iter().map(|e| e.name.as_str()).collect();
    let held = if defined.is_empty() { "this session has defined no enzymes".to_string() } else { format!("this session defined {}", defined.join(", ")) };
    bad(cmd, format!("no enzyme this session defined is called {quoted:?}; {held}"))
}
