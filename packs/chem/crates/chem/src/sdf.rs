//! Structure lists: SD files, from the published CTfile format description. Each record is a MOL
//! connection table ending in `M  END`, then data items (`> <NAME>` header, value lines, a blank
//! line), then `$$$$`. Records keep their connection table as text and are read into a molecule
//! only when drawn, so a long list opens fast and one broken record does not spoil the rest.

use std::sync::Arc;

use crate::ChemError;

/// Most records in one list.
pub const MAX_SDF_RECORDS: usize = 500_000;
/// Largest list read.
pub const MAX_SDF_BYTES: usize = 512 << 20;
/// Most data items kept per record, and longest value kept.
const MAX_FIELDS: usize = 256;
const MAX_VALUE: usize = 64 << 10;
/// Records looked at to choose the list's field names.
const FIELD_SCAN: usize = 1000;

/// One record: its name (the first line), its connection table as text, its data items in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub block: String,
    pub fields: Vec<(String, String)>,
}

impl Record {
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

/// The records of an SD file. Cloning shares them, so undo snapshots stay cheap.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StructureList {
    records: Arc<Vec<Record>>,
}

impl StructureList {
    pub fn from_records(records: Vec<Record>) -> StructureList {
        StructureList { records: Arc::new(records) }
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn get(&self, i: usize) -> Option<&Record> {
        self.records.get(i)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Record> {
        self.records.iter()
    }

    /// Data item names in the order they first appear (over the first records).
    pub fn field_names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for r in self.records.iter().take(FIELD_SCAN) {
            for (n, _) in &r.fields {
                if !out.contains(n) {
                    out.push(n.clone());
                }
            }
        }
        out
    }
}

/// The name of a data item header: `> 25 <NAME> (extra)` gives `NAME`.
fn header_name(line: &str) -> String {
    let rest = line.get(1..).unwrap_or("");
    match rest.find('<').and_then(|a| rest.get(a + 1..).and_then(|r| r.find('>').map(|b| (a + 1, a + 1 + b)))) {
        Some((a, b)) => rest.get(a..b).unwrap_or("").trim().to_string(),
        None => rest.trim().to_string(),
    }
}

/// Read every record of an SD file.
pub fn read_sdf(text: &str) -> Result<StructureList, ChemError> {
    if text.len() > MAX_SDF_BYTES {
        return Err(ChemError::Parse(format!("the structure list is larger than {} MB", MAX_SDF_BYTES >> 20)));
    }
    let mut records = Vec::new();
    let mut block: Vec<&str> = Vec::new();
    let mut fields: Vec<(String, String)> = Vec::new();
    let mut in_block = true;
    let mut item: Option<(String, Vec<&str>)> = None;
    let mut tables = 0usize;

    let finish_item = |item: &mut Option<(String, Vec<&str>)>, fields: &mut Vec<(String, String)>| {
        if let Some((name, lines)) = item.take()
            && fields.len() < MAX_FIELDS
        {
            let value: String = lines.join("\n").chars().take(MAX_VALUE).collect();
            fields.push((name, value));
        }
    };

    for raw in text.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if line.starts_with("$$$$") {
            finish_item(&mut item, &mut fields);
            if block.iter().any(|l| !l.trim().is_empty()) {
                if records.len() >= MAX_SDF_RECORDS {
                    return Err(ChemError::TooLarge(MAX_SDF_RECORDS));
                }
                if block.get(3).is_some_and(|c| c.contains("V2000") || c.contains("V3000")) {
                    tables += 1;
                }
                records.push(Record {
                    name: block.first().map(|l| l.trim().to_string()).unwrap_or_default(),
                    block: block.join("\n"),
                    fields: std::mem::take(&mut fields),
                });
            }
            block.clear();
            fields.clear();
            in_block = true;
            continue;
        }
        if in_block {
            block.push(line);
            if line.starts_with("M  END") {
                in_block = false;
            }
            continue;
        }
        if line.starts_with('>') {
            finish_item(&mut item, &mut fields);
            item = Some((header_name(line), Vec::new()));
        } else if line.trim().is_empty() {
            finish_item(&mut item, &mut fields);
        } else if let Some((_, lines)) = item.as_mut() {
            lines.push(line);
        }
    }
    // The last record may lack its closing `$$$$`.
    finish_item(&mut item, &mut fields);
    if block.iter().any(|l| !l.trim().is_empty()) {
        if records.len() >= MAX_SDF_RECORDS {
            return Err(ChemError::TooLarge(MAX_SDF_RECORDS));
        }
        if block.get(3).is_some_and(|c| c.contains("V2000") || c.contains("V3000")) {
            tables += 1;
        }
        records.push(Record { name: block.first().map(|l| l.trim().to_string()).unwrap_or_default(), block: block.join("\n"), fields });
    }
    if tables == 0 {
        return Err(ChemError::Parse("not a structure list: no record has a connection table".into()));
    }
    Ok(StructureList::from_records(records))
}

/// Write records as an SD file.
pub fn write_sdf<'a>(records: impl IntoIterator<Item = &'a Record>) -> String {
    let mut out = String::new();
    for r in records {
        out.push_str(r.block.trim_end_matches(['\n', '\r']));
        out.push('\n');
        if !r.block.lines().any(|l| l.starts_with("M  END")) {
            out.push_str("M  END\n");
        }
        for (name, value) in &r.fields {
            let name: String = name.chars().filter(|c| *c != '<' && *c != '>' && *c != '\n').collect();
            out.push_str(&format!("> <{name}>\n"));
            // A blank line ends a value, so blank lines inside one are dropped.
            for l in value.lines().filter(|l| !l.trim().is_empty()) {
                out.push_str(l);
                out.push('\n');
            }
            out.push('\n');
        }
        out.push_str("$$$$\n");
    }
    out
}
