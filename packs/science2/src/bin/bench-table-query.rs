#![forbid(unsafe_code)]
//! Audited tabular data extractor & query engine for CSV, TSV, and OOXML Excel (`.xlsx`) workbooks.
//!
//! Designed to eliminate unjournalled extraction scripts when reproducing scientific papers:
//! - Reads `.xlsx` natively (pure-Rust ZIP central directory + `miniz_oxide` DEFLATE + OOXML XML),
//!   `.csv`, and `.tsv` files staged through the kernel's SHA-256 object store (`format: "bench-file"`).
//! - **OOXML font-run aware:** parses `xl/sharedStrings.xml` rich-text `<r><rPr><rFont val="..."/></rPr><t>...</t></r>`
//!   runs, inline `<is>` strings, and `xl/styles.xml` cell fonts. Detects Symbol-font runs (such as
//!   `m` rendered as `μ` in `(μA)` headers that font-blind parsers misread as `(mA)`), reports both
//!   raw XML and font-rendered text, and emits structured `font_run_alerts`.
//! - Supports `sheet`, `header_row` / `skip_rows`, `col_range` (e.g. `"E:G"` for multi-panel Source Data
//!   sheets), `row_range`, `columns`, `where` filters, `group_by`, `aggregate`, and `crosstab` (direct
//!   2D contingency table output for `hypothesis_test`).
//! - Emits clean RFC-4180 `out/extracted.csv` and `out/summary.csv` for direct `@rNNNN/extracted.csv`
//!   chaining into `fit`, `plot`, and `hypothesis_test`.

use bench_protocol::{Request, done, fail, out};
use bench_science::finite_json;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

// ---------------------------------------------------------------- base64 decoder (for inline xlsx_base64 selftests)

fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return Err(format!("invalid base64 byte 0x{b:02x}")),
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- pure-Rust ZIP reader (Central Directory)

fn u16_le(b: &[u8], off: usize) -> Result<u16, String> {
    let s = b.get(off..off + 2).ok_or_else(|| "unexpected EOF reading ZIP u16".to_string())?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn u32_le(b: &[u8], off: usize) -> Result<u32, String> {
    let s = b.get(off..off + 4).ok_or_else(|| "unexpected EOF reading ZIP u32".to_string())?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

struct ZipEntry {
    method: u16,
    comp_size: usize,
    local_offset: usize,
}

struct ZipArchive<'a> {
    data: &'a [u8],
    entries: HashMap<String, ZipEntry>,
}

impl<'a> ZipArchive<'a> {
    fn open(data: &'a [u8]) -> Result<Self, String> {
        if data.len() < 22 {
            return Err("file is too small to be a valid ZIP/XLSX archive".into());
        }
        // Locate End of Central Directory (PK\x05\x06) searching backwards up to 65557 bytes.
        let min_pos = data.len().saturating_sub(65557);
        let mut eocd = None;
        let mut i = data.len() - 22;
        loop {
            if &data[i..i + 4] == b"PK\x05\x06" {
                let comment_len = u16_le(data, i + 20)? as usize;
                if i + 22 + comment_len == data.len() {
                    eocd = Some(i);
                    break;
                }
            }
            if i == min_pos {
                break;
            }
            i -= 1;
        }
        let eocd = eocd.ok_or_else(|| "ZIP End-of-Central-Directory signature not found".to_string())?;
        let cd_count = u16_le(data, eocd + 10)? as usize;
        let cd_size = u32_le(data, eocd + 12)? as usize;
        let cd_off = u32_le(data, eocd + 16)? as usize;
        if cd_off.saturating_add(cd_size) > data.len() {
            return Err("ZIP central directory extends past end of file".into());
        }

        let mut entries = HashMap::with_capacity(cd_count);
        let mut pos = cd_off;
        for _ in 0..cd_count {
            if pos + 46 > data.len() || &data[pos..pos + 4] != b"PK\x01\x02" {
                return Err("malformed ZIP central directory entry".into());
            }
            let method = u16_le(data, pos + 10)?;
            let comp_size = u32_le(data, pos + 20)? as usize;
            let name_len = u16_le(data, pos + 28)? as usize;
            let extra_len = u16_le(data, pos + 30)? as usize;
            let comment_len = u16_le(data, pos + 32)? as usize;
            let local_offset = u32_le(data, pos + 42)? as usize;
            let name_end = pos + 46 + name_len;
            let name_bytes = data.get(pos + 46..name_end).ok_or_else(|| "truncated ZIP entry name".to_string())?;
            let name = String::from_utf8_lossy(name_bytes).replace('\\', "/");
            entries.insert(name, ZipEntry { method, comp_size, local_offset });
            pos = name_end + extra_len + comment_len;
        }
        Ok(ZipArchive { data, entries })
    }

    fn read_str(&self, name: &str) -> Result<Option<String>, String> {
        let Some(e) = self.entries.get(name) else {
            return Ok(None);
        };
        let lo = e.local_offset;
        if lo + 30 > self.data.len() || &self.data[lo..lo + 4] != b"PK\x03\x04" {
            return Err(format!("corrupt ZIP local header for '{name}'"));
        }
        let name_len = u16_le(self.data, lo + 26)? as usize;
        let extra_len = u16_le(self.data, lo + 28)? as usize;
        let data_start = lo + 30 + name_len + extra_len;
        let data_end = data_start.checked_add(e.comp_size).ok_or_else(|| "ZIP entry size overflow".to_string())?;
        let raw = self.data.get(data_start..data_end).ok_or_else(|| format!("truncated ZIP entry '{name}'"))?;
        let bytes = match e.method {
            0 => raw.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec(raw).map_err(|err| format!("deflate error in '{name}': {err:?}"))?,
            other => return Err(format!("unsupported ZIP compression method {other} in '{name}'")),
        };
        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    }
}

// ---------------------------------------------------------------- lightweight XML scanner & entity decoder

fn decode_xml_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'&' {
            if let Some(semi) = s[i..].find(';') {
                let ent = &s[i + 1..i + semi];
                let decoded = match ent {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
                    _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
                    _ => None,
                };
                if let Some(ch) = decoded {
                    out.push(ch);
                    i += semi + 1;
                    continue;
                }
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[derive(Debug)]
enum XmlTok<'a> {
    Start { name: &'a str, attrs: Vec<(&'a str, String)>, empty: bool },
    End { name: &'a str },
    Text(String),
}

fn strip_ns(name: &str) -> &str {
    name.rsplit_once(':').map(|(_, local)| local).unwrap_or(name)
}

fn parse_attrs(mut s: &str) -> Vec<(&str, String)> {
    let mut attrs = Vec::new();
    loop {
        s = s.trim_start();
        if s.is_empty() {
            break;
        }
        let Some(eq) = s.find('=') else { break };
        let key = strip_ns(s[..eq].trim());
        s = s[eq + 1..].trim_start();
        let Some(q) = s.chars().next() else { break };
        if q != '"' && q != '\'' {
            break;
        }
        s = &s[1..];
        let Some(end) = s.find(q) else { break };
        let val = decode_xml_entities(&s[..end]);
        attrs.push((key, val));
        s = &s[end + 1..];
    }
    attrs
}

fn tokenize_xml(xml: &str) -> Vec<XmlTok<'_>> {
    let mut toks = Vec::new();
    let bytes = xml.as_bytes();
    let mut i = 0;
    let n = bytes.len();
    while i < n {
        if bytes[i] == b'<' {
            if xml[i..].starts_with("<!--") {
                if let Some(end) = xml[i + 4..].find("-->") {
                    i += 4 + end + 3;
                    continue;
                } else {
                    break;
                }
            }
            if xml[i..].starts_with("<![CDATA[") {
                if let Some(end) = xml[i + 9..].find("]]>") {
                    toks.push(XmlTok::Text(xml[i + 9..i + 9 + end].to_string()));
                    i += 9 + end + 3;
                    continue;
                } else {
                    break;
                }
            }
            if xml[i..].starts_with("<?") || xml[i..].starts_with("<!") {
                if let Some(end) = xml[i..].find('>') {
                    i += end + 1;
                    continue;
                } else {
                    break;
                }
            }
            // Find closing '>' outside quoted attribute values.
            let mut j = i + 1;
            let mut quote: Option<u8> = None;
            while j < n {
                let b = bytes[j];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    break;
                }
                j += 1;
            }
            if j >= n {
                break;
            }
            let inner = xml[i + 1..j].trim();
            if let Some(rest) = inner.strip_prefix('/') {
                toks.push(XmlTok::End { name: strip_ns(rest.trim()) });
            } else {
                let (body, empty) = if let Some(b) = inner.strip_suffix('/') { (b.trim_end(), true) } else { (inner, false) };
                let split_at = body.find(|c: char| c.is_ascii_whitespace()).unwrap_or(body.len());
                let name = strip_ns(&body[..split_at]);
                let attrs = if split_at < body.len() { parse_attrs(&body[split_at..]) } else { Vec::new() };
                toks.push(XmlTok::Start { name, attrs, empty });
            }
            i = j + 1;
        } else {
            let start = i;
            while i < n && bytes[i] != b'<' {
                i += 1;
            }
            let text = decode_xml_entities(&xml[start..i]);
            if !text.is_empty() {
                toks.push(XmlTok::Text(text));
            }
        }
    }
    toks
}

fn attr_val<'a>(attrs: &'a [(&'a str, String)], key: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str())
}

// ---------------------------------------------------------------- OOXML Symbol font translation

fn is_symbol_font(font: &str) -> bool {
    let f = font.trim().to_ascii_lowercase();
    f == "symbol" || f == "symbolmt" || f == "symbol std"
}

/// Standard Adobe/Windows Symbol font ASCII -> Unicode Greek/Math mapping.
fn translate_symbol_font(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'a' => 'α', 'b' => 'β', 'c' => 'χ', 'd' => 'δ', 'e' => 'ε', 'f' => 'φ', 'g' => 'γ',
            'h' => 'η', 'i' => 'ι', 'j' => 'ϕ', 'k' => 'κ', 'l' => 'λ', 'm' => 'μ', 'n' => 'ν',
            'o' => 'ο', 'p' => 'π', 'q' => 'θ', 'r' => 'ρ', 's' => 'σ', 't' => 'τ', 'u' => 'υ',
            'v' => 'ϖ', 'w' => 'ω', 'x' => 'ξ', 'y' => 'ψ', 'z' => 'ζ',
            'A' => 'Α', 'B' => 'Β', 'C' => 'Χ', 'D' => 'Δ', 'E' => 'Ε', 'F' => 'Φ', 'G' => 'Γ',
            'H' => 'Η', 'I' => 'Ι', 'J' => 'ϑ', 'K' => 'Κ', 'L' => 'Λ', 'M' => 'Μ', 'N' => 'Ν',
            'O' => 'Ο', 'P' => 'Π', 'Q' => 'Θ', 'R' => 'Ρ', 'S' => 'Σ', 'T' => 'Τ', 'U' => 'Υ',
            'V' => 'ς', 'W' => 'Ω', 'X' => 'Ξ', 'Y' => 'Ψ', 'Z' => 'Ζ',
            other => other,
        })
        .collect()
}

// ---------------------------------------------------------------- Excel column helpers

fn col_letters_to_idx(letters: &str) -> Option<usize> {
    let mut acc: usize = 0;
    let mut seen = false;
    for ch in letters.chars() {
        if !ch.is_ascii_alphabetic() {
            return None;
        }
        seen = true;
        acc = acc.checked_mul(26)?.checked_add((ch.to_ascii_uppercase() as u8 - b'A' + 1) as usize)?;
    }
    if seen { Some(acc - 1) } else { None }
}

fn idx_to_col_letters(mut idx: usize) -> String {
    let mut buf = Vec::new();
    loop {
        buf.push((b'A' + (idx % 26) as u8) as char);
        if idx < 26 {
            break;
        }
        idx = idx / 26 - 1;
    }
    buf.into_iter().rev().collect()
}

fn parse_cell_ref(r: &str) -> Option<(usize, usize)> {
    let split = r.find(|c: char| c.is_ascii_digit())?;
    let col = col_letters_to_idx(&r[..split])?;
    let row: usize = r[split..].parse().ok()?;
    Some((row, col))
}

// ---------------------------------------------------------------- OOXML Workbook Loader

#[derive(Clone, Debug)]
struct SharedStr {
    raw: String,
    display: String,
    symbol_font: Option<String>,
}

#[derive(Clone, Debug)]
struct FontAlert {
    cell: String,
    row: usize,
    col: String,
    font: String,
    raw: String,
    display: String,
}

#[derive(Clone, Debug)]
struct SheetRow {
    source_row: usize, // 1-based physical row number
    raw_cells: Vec<String>,
    display_cells: Vec<String>,
}

struct LoadedTable {
    format: String,
    sheets: Vec<String>,
    sheet_name: Option<String>,
    rows: Vec<SheetRow>,
    font_alerts: Vec<FontAlert>,
}

fn parse_styles_symbol_xf(xml: &str) -> Vec<Option<String>> {
    let toks = tokenize_xml(xml);
    let mut fonts: Vec<Option<String>> = Vec::new();
    let mut in_fonts = false;
    let mut in_font = false;
    let mut cur_font_name: Option<String> = None;
    let mut cur_charset_symbol = false;

    let mut xf_fonts: Vec<Option<String>> = Vec::new();
    let mut in_cell_xfs = false;

    for tok in toks {
        match tok {
            XmlTok::Start { name, attrs, empty } => match name {
                "fonts" => in_fonts = true,
                "font" if in_fonts => {
                    in_font = true;
                    cur_font_name = None;
                    cur_charset_symbol = false;
                    if empty {
                        fonts.push(None);
                        in_font = false;
                    }
                }
                "name" if in_font => {
                    if let Some(v) = attr_val(&attrs, "val") {
                        cur_font_name = Some(v.to_string());
                    }
                }
                "charset" if in_font => {
                    if attr_val(&attrs, "val") == Some("2") {
                        cur_charset_symbol = true;
                    }
                }
                "cellXfs" => in_cell_xfs = true,
                "xf" if in_cell_xfs => {
                    let fid = attr_val(&attrs, "fontId").and_then(|s| s.parse::<usize>().ok());
                    let sym = fid.and_then(|i| fonts.get(i).cloned().flatten());
                    xf_fonts.push(sym);
                }
                _ => {}
            },
            XmlTok::End { name } => match name {
                "fonts" => in_fonts = false,
                "font" if in_font => {
                    let sym = match &cur_font_name {
                        Some(f) if is_symbol_font(f) || cur_charset_symbol => Some(f.clone()),
                        None if cur_charset_symbol => Some("Symbol".to_string()),
                        _ => None,
                    };
                    fonts.push(sym);
                    in_font = false;
                }
                "cellXfs" => in_cell_xfs = false,
                _ => {}
            },
            XmlTok::Text(_) => {}
        }
    }
    xf_fonts
}

fn parse_shared_strings(xml: &str) -> Vec<SharedStr> {
    let toks = tokenize_xml(xml);
    let mut out = Vec::new();
    let mut in_si = false;
    let mut in_r = false;
    let mut in_t = false;
    let mut cur_raw = String::new();
    let mut cur_disp = String::new();
    let mut cur_si_sym_font: Option<String> = None;
    let mut run_font: Option<String> = None;
    let mut run_charset_sym = false;

    for tok in toks {
        match tok {
            XmlTok::Start { name, attrs, empty } => match name {
                "si" => {
                    in_si = true;
                    cur_raw.clear();
                    cur_disp.clear();
                    cur_si_sym_font = None;
                    if empty {
                        out.push(SharedStr { raw: String::new(), display: String::new(), symbol_font: None });
                        in_si = false;
                    }
                }
                "r" if in_si => {
                    in_r = true;
                    run_font = None;
                    run_charset_sym = false;
                    if empty {
                        in_r = false;
                    }
                }
                "rFont" if in_r => {
                    if let Some(v) = attr_val(&attrs, "val") {
                        run_font = Some(v.to_string());
                    }
                }
                "charset" if in_r => {
                    if attr_val(&attrs, "val") == Some("2") {
                        run_charset_sym = true;
                    }
                }
                "t" if in_si => {
                    if !empty {
                        in_t = true;
                    }
                }
                _ => {}
            },
            XmlTok::End { name } => match name {
                "t" => in_t = false,
                "r" => {
                    in_r = false;
                    run_font = None;
                    run_charset_sym = false;
                }
                "si" if in_si => {
                    out.push(SharedStr {
                        raw: std::mem::take(&mut cur_raw),
                        display: std::mem::take(&mut cur_disp),
                        symbol_font: cur_si_sym_font.take(),
                    });
                    in_si = false;
                }
                _ => {}
            },
            XmlTok::Text(txt) if in_t => {
                cur_raw.push_str(&txt);
                let is_sym = run_font.as_deref().is_some_and(is_symbol_font) || run_charset_sym;
                if is_sym {
                    let translated = translate_symbol_font(&txt);
                    if translated != txt && cur_si_sym_font.is_none() {
                        cur_si_sym_font = Some(run_font.clone().unwrap_or_else(|| "Symbol".to_string()));
                    }
                    cur_disp.push_str(&translated);
                } else {
                    cur_disp.push_str(&txt);
                }
            }
            XmlTok::Text(_) => {}
        }
    }
    out
}

fn load_xlsx(bytes: &[u8], requested_sheet: Option<&str>) -> Result<LoadedTable, String> {
    let zip = ZipArchive::open(bytes)?;

    // 1. Workbook sheets -> (name, r:id)
    let wb_xml = zip.read_str("xl/workbook.xml")?.ok_or_else(|| "XLSX missing xl/workbook.xml".to_string())?;
    let mut sheet_entries: Vec<(String, String)> = Vec::new();
    for tok in tokenize_xml(&wb_xml) {
        if let XmlTok::Start { name: "sheet", attrs, .. } = tok {
            if let (Some(sname), Some(rid)) = (attr_val(&attrs, "name"), attr_val(&attrs, "id")) {
                sheet_entries.push((sname.to_string(), rid.to_string()));
            }
        }
    }
    if sheet_entries.is_empty() {
        return Err("XLSX workbook contains no sheets".into());
    }

    // 2. Relationships: Id -> Target
    let rels_xml = zip.read_str("xl/_rels/workbook.xml.rels")?.ok_or_else(|| "XLSX missing xl/_rels/workbook.xml.rels".to_string())?;
    let mut rel_targets: HashMap<String, String> = HashMap::new();
    for tok in tokenize_xml(&rels_xml) {
        if let XmlTok::Start { name: "Relationship", attrs, .. } = tok {
            if let (Some(id), Some(target)) = (attr_val(&attrs, "Id"), attr_val(&attrs, "Target")) {
                let norm = if let Some(stripped) = target.strip_prefix('/') {
                    stripped.to_string()
                } else if target.starts_with("xl/") {
                    target.to_string()
                } else {
                    format!("xl/{target}")
                };
                rel_targets.insert(id.to_string(), norm);
            }
        }
    }

    let sheet_names: Vec<String> = sheet_entries.iter().map(|(n, _)| n.clone()).collect();
    let chosen_idx = if let Some(req_s) = requested_sheet {
        if let Some(i) = sheet_names.iter().position(|n| n == req_s) {
            i
        } else if let Ok(one_based) = req_s.parse::<usize>() {
            if one_based >= 1 && one_based <= sheet_names.len() {
                one_based - 1
            } else {
                return Err(format!("sheet index {one_based} out of range (1..={}); sheets: {}", sheet_names.len(), sheet_names.join(", ")));
            }
        } else {
            return Err(format!("sheet '{req_s}' not found; available sheets: {}", sheet_names.join(", ")));
        }
    } else {
        0
    };
    let (chosen_name, chosen_rid) = &sheet_entries[chosen_idx];
    let sheet_path = rel_targets.get(chosen_rid).ok_or_else(|| format!("missing relationship for sheet '{chosen_name}' ({chosen_rid})"))?;
    let sheet_xml = zip.read_str(sheet_path)?.ok_or_else(|| format!("missing worksheet XML '{sheet_path}'"))?;

    // 3. Shared strings & styles
    let shared_strings = match zip.read_str("xl/sharedStrings.xml")? {
        Some(s) => parse_shared_strings(&s),
        None => Vec::new(),
    };
    let xf_symbol_fonts = match zip.read_str("xl/styles.xml")? {
        Some(s) => parse_styles_symbol_xf(&s),
        None => Vec::new(),
    };

    // 4. Parse worksheet rows & cells
    let toks = tokenize_xml(&sheet_xml);
    let mut rows: Vec<SheetRow> = Vec::new();
    let mut font_alerts: Vec<FontAlert> = Vec::new();

    let mut cur_row_num = 0usize;
    let mut cur_row_raw: BTreeMap<usize, String> = BTreeMap::new();
    let mut cur_row_disp: BTreeMap<usize, String> = BTreeMap::new();
    let mut in_row = false;

    let mut in_cell = false;
    let mut cell_ref = String::new();
    let mut cell_col = 0usize;
    let mut next_col = 0usize;
    let mut cell_type = String::new();
    let mut cell_style: Option<usize> = None;
    let mut in_v = false;
    let mut in_is = false;
    let mut in_is_r = false;
    let mut in_is_t = false;
    let mut is_run_font: Option<String> = None;
    let mut is_run_charset_sym = false;
    let mut val_buf = String::new();
    let mut is_raw = String::new();
    let mut is_disp = String::new();
    let mut is_sym_font: Option<String> = None;

    for tok in toks {
        match tok {
            XmlTok::Start { name, attrs, empty } => match name {
                "row" => {
                    in_row = true;
                    cur_row_num = attr_val(&attrs, "r").and_then(|s| s.parse().ok()).unwrap_or(cur_row_num + 1);
                    cur_row_raw.clear();
                    cur_row_disp.clear();
                    next_col = 0;
                    if empty {
                        in_row = false;
                    }
                }
                "c" if in_row => {
                    in_cell = !empty;
                    cell_ref = attr_val(&attrs, "r").unwrap_or("").to_string();
                    if let Some((r_num, c_idx)) = parse_cell_ref(&cell_ref) {
                        cur_row_num = r_num;
                        cell_col = c_idx;
                    } else {
                        cell_col = next_col;
                        cell_ref = format!("{}{}", idx_to_col_letters(cell_col), cur_row_num);
                    }
                    next_col = cell_col + 1;
                    cell_type = attr_val(&attrs, "t").unwrap_or("").to_string();
                    cell_style = attr_val(&attrs, "s").and_then(|s| s.parse().ok());
                    val_buf.clear();
                    is_raw.clear();
                    is_disp.clear();
                    is_sym_font = None;
                    in_v = false;
                    in_is = false;
                }
                "v" if in_cell && !empty => in_v = true,
                "is" if in_cell && !empty => in_is = true,
                "r" if in_is && !empty => {
                    in_is_r = true;
                    is_run_font = None;
                    is_run_charset_sym = false;
                }
                "rFont" if in_is_r => {
                    if let Some(v) = attr_val(&attrs, "val") {
                        is_run_font = Some(v.to_string());
                    }
                }
                "charset" if in_is_r => {
                    if attr_val(&attrs, "val") == Some("2") {
                        is_run_charset_sym = true;
                    }
                }
                "t" if in_is && !empty => in_is_t = true,
                _ => {}
            },
            XmlTok::End { name } => match name {
                "v" => in_v = false,
                "t" if in_is => in_is_t = false,
                "r" if in_is => {
                    in_is_r = false;
                    is_run_font = None;
                    is_run_charset_sym = false;
                }
                "is" => in_is = false,
                "c" if in_cell => {
                    in_cell = false;
                    let style_sym = cell_style.and_then(|s| xf_symbol_fonts.get(s).cloned().flatten());
                    let (raw, disp, sym_font) = match cell_type.as_str() {
                        "s" => {
                            if let Some(ss) = val_buf.trim().parse::<usize>().ok().and_then(|i| shared_strings.get(i)) {
                                if ss.symbol_font.is_some() {
                                    (ss.raw.clone(), ss.display.clone(), ss.symbol_font.clone())
                                } else if let Some(ref sf) = style_sym {
                                    let tr = translate_symbol_font(&ss.raw);
                                    let alert_f = if tr != ss.raw { Some(sf.clone()) } else { None };
                                    (ss.raw.clone(), tr, alert_f)
                                } else {
                                    (ss.raw.clone(), ss.display.clone(), None)
                                }
                            } else {
                                (String::new(), String::new(), None)
                            }
                        }
                        "inlineStr" => {
                            if is_sym_font.is_some() {
                                (is_raw.clone(), is_disp.clone(), is_sym_font.clone())
                            } else if let Some(ref sf) = style_sym {
                                let tr = translate_symbol_font(&is_raw);
                                let alert_f = if tr != is_raw { Some(sf.clone()) } else { None };
                                (is_raw.clone(), tr, alert_f)
                            } else {
                                (is_raw.clone(), is_disp.clone(), None)
                            }
                        }
                        "b" => {
                            let s = if val_buf.trim() == "1" { "true" } else { "false" }.to_string();
                            (s.clone(), s, None)
                        }
                        _ => {
                            let s = val_buf.clone();
                            if let Some(ref sf) = style_sym {
                                let tr = translate_symbol_font(&s);
                                let alert_f = if tr != s { Some(sf.clone()) } else { None };
                                (s, tr, alert_f)
                            } else {
                                (s.clone(), s, None)
                            }
                        }
                    };
                    if let Some(font) = sym_font {
                        if raw != disp {
                            font_alerts.push(FontAlert {
                                cell: cell_ref.clone(),
                                row: cur_row_num,
                                col: idx_to_col_letters(cell_col),
                                font,
                                raw: raw.clone(),
                                display: disp.clone(),
                            });
                        }
                    }
                    if !raw.is_empty() || !disp.is_empty() {
                        cur_row_raw.insert(cell_col, raw);
                        cur_row_disp.insert(cell_col, disp);
                    }
                }
                "row" if in_row => {
                    in_row = false;
                    if let Some(&max_col) = cur_row_raw.keys().max() {
                        let mut raw_vec = vec![String::new(); max_col + 1];
                        let mut disp_vec = vec![String::new(); max_col + 1];
                        for (c, v) in cur_row_raw.iter() {
                            raw_vec[*c] = v.clone();
                        }
                        for (c, v) in cur_row_disp.iter() {
                            disp_vec[*c] = v.clone();
                        }
                        rows.push(SheetRow { source_row: cur_row_num, raw_cells: raw_vec, display_cells: disp_vec });
                    }
                }
                _ => {}
            },
            XmlTok::Text(txt) => {
                if in_v {
                    val_buf.push_str(&txt);
                } else if in_is_t {
                    is_raw.push_str(&txt);
                    let is_sym = is_run_font.as_deref().is_some_and(is_symbol_font) || is_run_charset_sym;
                    if is_sym {
                        let tr = translate_symbol_font(&txt);
                        if tr != txt && is_sym_font.is_none() {
                            is_sym_font = Some(is_run_font.clone().unwrap_or_else(|| "Symbol".to_string()));
                        }
                        is_disp.push_str(&tr);
                    } else {
                        is_disp.push_str(&txt);
                    }
                }
            }
        }
    }

    Ok(LoadedTable {
        format: "xlsx".to_string(),
        sheets: sheet_names,
        sheet_name: Some(chosen_name.clone()),
        rows,
        font_alerts,
    })
}

// ---------------------------------------------------------------- CSV / TSV loader (RFC 4180)

fn parse_delimited(text: &str, delim: char) -> Vec<SheetRow> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut rows = Vec::new();
    let mut cur_row: Vec<String> = Vec::new();
    let mut cur_field = String::new();
    let mut in_quotes = false;
    let mut row_num = 1usize;
    let mut chars = text.chars().peekable();

    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    cur_field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                cur_field.push(c);
            }
        } else if c == '"' && cur_field.is_empty() {
            in_quotes = true;
        } else if c == delim {
            cur_row.push(cur_field.trim().to_string());
            cur_field.clear();
        } else if c == '\r' || c == '\n' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            cur_row.push(cur_field.trim().to_string());
            cur_field.clear();
            if cur_row.iter().any(|s| !s.is_empty()) {
                rows.push(SheetRow { source_row: row_num, raw_cells: cur_row.clone(), display_cells: cur_row });
            }
            cur_row = Vec::new();
            row_num += 1;
        } else {
            cur_field.push(c);
        }
    }
    if !cur_field.is_empty() || !cur_row.is_empty() {
        cur_row.push(cur_field.trim().to_string());
        if cur_row.iter().any(|s| !s.is_empty()) {
            rows.push(SheetRow { source_row: row_num, raw_cells: cur_row.clone(), display_cells: cur_row });
        }
    }
    rows
}

fn csv_escape(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

// ---------------------------------------------------------------- Filtering & Aggregation

#[derive(Clone)]
struct FilterSpec {
    col_idx: usize,
    op: String,
    value: Value,
}

fn eval_filter(cell: &str, f: &FilterSpec) -> bool {
    let trimmed = cell.trim();
    match f.op.as_str() {
        "not_null" => !trimmed.is_empty(),
        "is_null" => trimmed.is_empty(),
        "contains" => {
            let needle = f.value.as_str().unwrap_or("");
            trimmed.contains(needle)
        }
        "in" => {
            let Some(arr) = f.value.as_array() else { return false };
            arr.iter().any(|v| {
                if let (Some(nv), Ok(cv)) = (v.as_f64(), trimmed.parse::<f64>()) {
                    (cv - nv).abs() <= 1e-12
                } else if let Some(sv) = v.as_str() {
                    trimmed == sv
                } else {
                    trimmed == v.to_string()
                }
            })
        }
        op @ ("eq" | "ne" | "gt" | "ge" | "lt" | "le") => {
            if let Some(target_num) = f.value.as_f64() {
                let Ok(cv) = trimmed.parse::<f64>() else { return false };
                if !cv.is_finite() {
                    return false;
                }
                match op {
                    "eq" => (cv - target_num).abs() <= 1e-12,
                    "ne" => (cv - target_num).abs() > 1e-12,
                    "gt" => cv > target_num,
                    "ge" => cv >= target_num,
                    "lt" => cv < target_num,
                    "le" => cv <= target_num,
                    _ => false,
                }
            } else {
                let target_str = f.value.as_str().map(String::from).unwrap_or_else(|| f.value.to_string());
                match op {
                    "eq" => trimmed == target_str,
                    "ne" => trimmed != target_str,
                    "gt" => trimmed > target_str.as_str(),
                    "ge" => trimmed >= target_str.as_str(),
                    "lt" => trimmed < target_str.as_str(),
                    "le" => trimmed <= target_str.as_str(),
                    _ => false,
                }
            }
        }
        _ => false,
    }
}

fn col_numeric_stats(vals: &[f64], missing: usize) -> Value {
    let n = vals.len();
    if n == 0 {
        return json!({"n": 0, "missing": missing, "min": null, "max": null, "mean": null, "sd": null, "sum": null, "median": null});
    }
    let sum: f64 = vals.iter().sum();
    let mean = sum / n as f64;
    let var = if n > 1 {
        vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n as f64 - 1.0)
    } else {
        f64::NAN
    };
    let mut sorted = vals.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let median = if n % 2 == 1 { sorted[n / 2] } else { 0.5 * (sorted[n / 2 - 1] + sorted[n / 2]) };
    json!({
        "n": n,
        "missing": missing,
        "min": finite_json(sorted[0]),
        "max": finite_json(sorted[n - 1]),
        "mean": finite_json(mean),
        "sd": finite_json(var.sqrt()),
        "sum": finite_json(sum),
        "median": finite_json(median),
    })
}

fn compute_agg(rows: &[&Vec<String>], col_idx: usize, func: &str) -> Value {
    if func == "count" {
        let c = rows.iter().filter(|r| r.get(col_idx).is_some_and(|s| !s.trim().is_empty())).count();
        return json!(c);
    }
    let nums: Vec<f64> = rows
        .iter()
        .filter_map(|r| r.get(col_idx).and_then(|s| s.trim().parse::<f64>().ok()).filter(|x| x.is_finite()))
        .collect();
    let n = nums.len();
    if func == "count_nonzero" {
        return json!(nums.iter().filter(|&&x| x != 0.0).count());
    }
    if n == 0 {
        return Value::Null;
    }
    match func {
        "sum" => finite_json(nums.iter().sum::<f64>()),
        "mean" => finite_json(nums.iter().sum::<f64>() / n as f64),
        "sd" => {
            if n < 2 {
                Value::Null
            } else {
                let m = nums.iter().sum::<f64>() / n as f64;
                let var = nums.iter().map(|v| (v - m).powi(2)).sum::<f64>() / (n as f64 - 1.0);
                finite_json(var.sqrt())
            }
        }
        "min" => finite_json(nums.iter().copied().fold(f64::INFINITY, f64::min)),
        "max" => finite_json(nums.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
        "median" => {
            let mut s = nums;
            s.sort_by(|a, b| a.total_cmp(b));
            finite_json(if n % 2 == 1 { s[n / 2] } else { 0.5 * (s[n / 2 - 1] + s[n / 2]) })
        }
        other => fail(&format!("unknown aggregate function '{other}'"), Some("use count, count_nonzero, sum, mean, sd, min, max, or median")),
    }
}

fn parse_col_range(spec: &str) -> Result<(usize, usize), String> {
    let parts: Vec<&str> = spec.split(':').map(str::trim).collect();
    if parts.len() != 2 {
        return Err(format!("col_range '{spec}' must look like 'A:C' or 'E:G'"));
    }
    let c1 = col_letters_to_idx(parts[0]).ok_or_else(|| format!("bad start column '{}' in col_range", parts[0]))?;
    let c2 = col_letters_to_idx(parts[1]).ok_or_else(|| format!("bad end column '{}' in col_range", parts[1]))?;
    if c2 < c1 {
        return Err(format!("col_range end '{}' precedes start '{}'", parts[1], parts[0]));
    }
    Ok((c1, c2))
}

fn main() {
    let req = Request::read();
    let mut warnings: Vec<String> = Vec::new();
    let normalize_symbol = req.bool("normalize_symbol_font").unwrap_or(true);
    let inspect_only = req.bool("inspect_only").unwrap_or(false);
    let fmt_req = req.str("format").unwrap_or("auto");

    let loaded = if let Some(b64) = req.str("xlsx_base64") {
        let bytes = decode_base64(b64).unwrap_or_else(|e| fail(&format!("bad xlsx_base64: {e}"), None));
        load_xlsx(&bytes, req.str("sheet")).unwrap_or_else(|e| fail(&format!("cannot parse xlsx_base64: {e}"), None))
    } else if let Some(path) = req.str("file") {
        let bytes = std::fs::read(path).unwrap_or_else(|e| fail(&format!("cannot read file '{path}': {e}"), Some("pass file=\"@r0001/data.xlsx\" from invntr import")));
        let is_zip = bytes.len() >= 4 && &bytes[..4] == b"PK\x03\x04";
        let lower = path.to_ascii_lowercase();
        let fmt = if fmt_req != "auto" {
            fmt_req
        } else if is_zip || lower.ends_with(".xlsx") {
            "xlsx"
        } else if lower.ends_with(".tsv") || lower.ends_with(".tab") {
            "tsv"
        } else {
            "csv"
        };
        if fmt == "xlsx" {
            load_xlsx(&bytes, req.str("sheet")).unwrap_or_else(|e| fail(&format!("cannot parse XLSX '{path}': {e}"), None))
        } else {
            let delim = req.str("delimiter").and_then(|s| s.chars().next()).unwrap_or(if fmt == "tsv" { '\t' } else { ',' });
            let text = String::from_utf8_lossy(&bytes);
            LoadedTable {
                format: fmt.to_string(),
                sheets: Vec::new(),
                sheet_name: None,
                rows: parse_delimited(&text, delim),
                font_alerts: Vec::new(),
            }
        }
    } else if let Some(data) = req.str("data") {
        let fmt = if fmt_req == "tsv" { "tsv" } else { "csv" };
        let delim = req.str("delimiter").and_then(|s| s.chars().next()).unwrap_or(if fmt == "tsv" { '\t' } else { ',' });
        LoadedTable {
            format: fmt.to_string(),
            sheets: Vec::new(),
            sheet_name: None,
            rows: parse_delimited(data, delim),
            font_alerts: Vec::new(),
        }
    } else {
        fail("no input table given", Some("pass file=\"@r0001/data.xlsx\" (or .csv/.tsv), or inline data=\"...\""));
    };

    if loaded.rows.is_empty() {
        fail("input table has no non-empty rows", Some("check sheet name or file contents"));
    }

    // Column slice (optional col_range like "E:G" for multi-panel Source Data sheets).
    let col_bounds = req.str("col_range").map(|s| parse_col_range(s).unwrap_or_else(|e| fail(&e, Some("write col_range=\"A:C\""))));

    // Header row (1-based physical row number, or skip_rows + 1).
    let skip_rows = req.inputs.get("skip_rows").and_then(Value::as_u64).unwrap_or(0) as usize;
    let header_row_num = req.inputs.get("header_row").and_then(Value::as_u64).map(|h| h as usize).unwrap_or(skip_rows + 1);

    let header_pos = loaded
        .rows
        .iter()
        .position(|r| r.source_row >= header_row_num)
        .unwrap_or_else(|| fail(&format!("header_row {header_row_num} is past the last row of the sheet"), Some("use inspect_only=true to see available rows")));
    let header_row = &loaded.rows[header_pos];

    let max_cols = loaded.rows[header_pos..].iter().map(|r| r.raw_cells.len()).max().unwrap_or(0);
    let (c_start, c_end) = match col_bounds {
        Some((a, b)) => (a, b.min(max_cols.saturating_sub(1))),
        None => (0, max_cols.saturating_sub(1)),
    };
    if c_start >= max_cols {
        fail(&format!("col_range starts past the widest row ({max_cols} columns)"), Some("check col_range against sheet width"));
    }

    let mut headers_raw: Vec<String> = Vec::new();
    let mut headers_disp: Vec<String> = Vec::new();
    let mut headers_active: Vec<String> = Vec::new();
    let mut seen_names: HashMap<String, usize> = HashMap::new();
    let mut col_meta: Vec<Value> = Vec::new();

    for c in c_start..=c_end {
        let raw = header_row.raw_cells.get(c).cloned().unwrap_or_default().trim().to_string();
        let disp = header_row.display_cells.get(c).cloned().unwrap_or_default().trim().to_string();
        let mut active = if normalize_symbol { disp.clone() } else { raw.clone() };
        if active.is_empty() {
            active = format!("col_{}", idx_to_col_letters(c));
        }
        let count = seen_names.entry(active.clone()).or_insert(0);
        *count += 1;
        if *count > 1 {
            let unique = format!("{active}_{}", *count);
            warnings.push(format!("duplicate header '{active}' in column {} disambiguated as '{unique}'", idx_to_col_letters(c)));
            active = unique;
        }
        headers_raw.push(raw.clone());
        headers_disp.push(disp.clone());
        headers_active.push(active.clone());
        col_meta.push(json!({
            "index": c - c_start,
            "sheet_col": idx_to_col_letters(c),
            "name": active,
            "raw_header": raw,
            "display_header": disp,
        }));
    }

    // Filter font alerts to active column slice (or whole sheet if no col_range).
    let scoped_alerts: Vec<&FontAlert> = loaded
        .font_alerts
        .iter()
        .filter(|a| {
            col_bounds.map_or(true, |(c1, c2)| {
                col_letters_to_idx(&a.col).is_some_and(|idx| idx >= c1 && idx <= c2)
            })
        })
        .collect();
    if !scoped_alerts.is_empty() {
        warnings.push(format!(
            "detected {} OOXML Symbol-font cell(s) where raw XML differs from rendered display text (e.g. {} raw {:?} -> display {:?}); normalize_symbol_font={}",
            scoped_alerts.len(),
            scoped_alerts[0].cell,
            scoped_alerts[0].raw,
            scoped_alerts[0].display,
            normalize_symbol
        ));
    }

    // Resolve column lookup helper (by active header, raw header, sheet column letter, or 1-based index).
    let find_col = |name: &str| -> usize {
        if let Some(i) = headers_active.iter().position(|h| h == name) {
            return i;
        }
        if let Some(i) = headers_raw.iter().position(|h| h == name) {
            return i;
        }
        if let Some(i) = (c_start..=c_end).position(|c| idx_to_col_letters(c).eq_ignore_ascii_case(name)) {
            return i;
        }
        if let Ok(one_based) = name.parse::<usize>() {
            if one_based >= 1 && one_based <= headers_active.len() {
                return one_based - 1;
            }
        }
        fail(&format!("unknown column '{name}'; available: {}", headers_active.join(", ")), Some("use a header name from columns or run with inspect_only=true"))
    };

    // Row range (optional 1-based physical row filter).
    let row_range = req.inputs.get("row_range").and_then(Value::as_array).map(|arr| {
        if arr.len() != 2 {
            fail("row_range must be [start_row, end_row]", Some("write row_range='[4, 250]'"));
        }
        let r1 = arr[0].as_u64().unwrap_or(1) as usize;
        let r2 = arr[1].as_u64().unwrap_or(usize::MAX as u64) as usize;
        (r1, r2)
    });

    // Build data rows sliced to [c_start..=c_end].
    let mut data_rows: Vec<(usize, Vec<String>)> = Vec::new();
    for r in &loaded.rows[header_pos + 1..] {
        if let Some((r1, r2)) = row_range {
            if r.source_row < r1 || r.source_row > r2 {
                continue;
            }
        }
        let src = if normalize_symbol { &r.display_cells } else { &r.raw_cells };
        let mut sliced = Vec::with_capacity(c_end - c_start + 1);
        for c in c_start..=c_end {
            sliced.push(src.get(c).cloned().unwrap_or_default().trim().to_string());
        }
        if sliced.iter().any(|s| !s.is_empty()) {
            data_rows.push((r.source_row, sliced));
        }
    }
    let total_data_rows = data_rows.len();

    // Parse where filters.
    let mut filters: Vec<FilterSpec> = Vec::new();
    if let Some(arr) = req.inputs.get("where").and_then(Value::as_array) {
        for item in arr {
            let Some(obj) = item.as_object() else {
                fail("each entry in 'where' must be an object {\"col\": ..., \"op\": ..., \"value\": ...}", None);
            };
            let col_name = obj.get("col").and_then(Value::as_str).unwrap_or_else(|| fail("where clause missing 'col'", None));
            let op = obj.get("op").and_then(Value::as_str).unwrap_or("eq").to_string();
            if !matches!(op.as_str(), "eq" | "ne" | "gt" | "ge" | "lt" | "le" | "in" | "contains" | "not_null" | "is_null") {
                fail(&format!("unknown where op '{op}'"), Some("use eq, ne, gt, ge, lt, le, in, contains, not_null, is_null"));
            }
            let val = obj.get("value").cloned().unwrap_or(Value::Null);
            filters.push(FilterSpec { col_idx: find_col(col_name), op, value: val });
        }
    }

    let matched: Vec<(usize, &Vec<String>)> = data_rows
        .iter()
        .filter(|(_, cells)| filters.iter().all(|f| eval_filter(cells.get(f.col_idx).map(String::as_str).unwrap_or(""), f)))
        .map(|(rn, cells)| (*rn, cells))
        .collect();

    // Projected columns.
    let selected_indices: Vec<usize> = if let Some(arr) = req.inputs.get("columns").and_then(Value::as_array) {
        arr.iter()
            .map(|v| {
                let s = v.as_str().unwrap_or_else(|| fail("'columns' entries must be strings", None));
                find_col(s)
            })
            .collect()
    } else {
        (0..headers_active.len()).collect()
    };
    let selected_names: Vec<String> = selected_indices.iter().map(|&i| headers_active[i].clone()).collect();

    // Numeric summary per selected column.
    let mut numeric_summary = Map::new();
    let mut summary_csv = String::from("column,n,missing,min,max,mean,sd,sum,median\n");
    for &idx in &selected_indices {
        let mut nums = Vec::new();
        let mut missing = 0usize;
        for (_, row) in &matched {
            let cell = row.get(idx).map(String::as_str).unwrap_or("");
            if cell.is_empty() {
                missing += 1;
            } else if let Ok(v) = cell.parse::<f64>() {
                if v.is_finite() {
                    nums.push(v);
                }
            }
        }
        let stats = col_numeric_stats(&nums, missing);
        let cname = &headers_active[idx];
        let fstr = |k: &str| stats.get(k).and_then(Value::as_f64).map(|x| format!("{x}")).unwrap_or_default();
        let _ = writeln!(
            summary_csv,
            "{},{},{},{},{},{},{},{},{}",
            csv_escape(cname),
            nums.len(),
            missing,
            fstr("min"),
            fstr("max"),
            fstr("mean"),
            fstr("sd"),
            fstr("sum"),
            fstr("median")
        );
        numeric_summary.insert(cname.clone(), stats);
    }

    // Optional group_by + aggregate.
    let mut aggregates_out = Value::Null;
    if let Some(agg_arr) = req.inputs.get("aggregate").and_then(Value::as_array) {
        let mut specs: Vec<(usize, String, String)> = Vec::new();
        for item in agg_arr {
            let Some(obj) = item.as_object() else {
                fail("each entry in 'aggregate' must be an object {\"col\": ..., \"fn\": ...}", None);
            };
            let cname = obj.get("col").and_then(Value::as_str).unwrap_or_else(|| fail("aggregate item missing 'col'", None));
            let func = obj.get("fn").and_then(Value::as_str).unwrap_or("count").to_string();
            let alias = obj.get("as").and_then(Value::as_str).map(String::from).unwrap_or_else(|| format!("{func}_{cname}"));
            specs.push((find_col(cname), func, alias));
        }

        if let Some(g_col) = req.str("group_by") {
            let gi = find_col(g_col);
            let mut groups: BTreeMap<String, Vec<&Vec<String>>> = BTreeMap::new();
            for (_, row) in &matched {
                let key = row.get(gi).cloned().unwrap_or_default();
                groups.entry(key).or_default().push(row);
            }
            let mut g_list = Vec::new();
            for (gval, grows) in groups {
                let mut m = Map::new();
                m.insert("group".into(), json!(gval));
                m.insert("n_rows".into(), json!(grows.len()));
                for (ci, func, alias) in &specs {
                    m.insert(alias.clone(), compute_agg(&grows, *ci, func));
                }
                g_list.push(Value::Object(m));
            }
            aggregates_out = Value::Array(g_list);
        } else {
            let all_rows: Vec<&Vec<String>> = matched.iter().map(|(_, r)| *r).collect();
            let mut m = Map::new();
            m.insert("n_rows".into(), json!(all_rows.len()));
            for (ci, func, alias) in &specs {
                m.insert(alias.clone(), compute_agg(&all_rows, *ci, func));
            }
            aggregates_out = Value::Object(m);
        }
    }

    // Optional crosstab -> 2D integer contingency table ready for hypothesis_test.
    let mut crosstab_out = Value::Null;
    if let Some(ct) = req.inputs.get("crosstab").and_then(Value::as_object) {
        let r_name = ct.get("rows").and_then(Value::as_str).unwrap_or_else(|| fail("crosstab requires 'rows' column name", None));
        let c_name = ct.get("cols").and_then(Value::as_str).unwrap_or_else(|| fail("crosstab requires 'cols' column name", None));
        let ri = find_col(r_name);
        let ci = find_col(c_name);
        let mut r_labels: Vec<String> = Vec::new();
        let mut c_labels: Vec<String> = Vec::new();
        let mut counts: BTreeMap<(String, String), u64> = BTreeMap::new();
        for (_, row) in &matched {
            let rv = row.get(ri).cloned().unwrap_or_default();
            let cv = row.get(ci).cloned().unwrap_or_default();
            if !r_labels.contains(&rv) { r_labels.push(rv.clone()); }
            if !c_labels.contains(&cv) { c_labels.push(cv.clone()); }
            *counts.entry((rv, cv)).or_insert(0) += 1;
        }
        r_labels.sort();
        c_labels.sort();
        let matrix: Vec<Vec<u64>> = r_labels
            .iter()
            .map(|rl| c_labels.iter().map(|cl| *counts.get(&(rl.clone(), cl.clone())).unwrap_or(&0)).collect())
            .collect();
        crosstab_out = json!({
            "rows_col": r_name,
            "cols_col": c_name,
            "row_labels": r_labels,
            "col_labels": c_labels,
            "table": matrix,
        });
    }

    // Preview rows (first 20 matched rows with 1-based physical source_row).
    let preview_rows: Vec<Value> = matched
        .iter()
        .take(20)
        .map(|(rn, row)| {
            let mut m = Map::new();
            m.insert("source_row".into(), json!(rn));
            for &idx in &selected_indices {
                let raw = row.get(idx).map(String::as_str).unwrap_or("");
                let val = if let Ok(f) = raw.parse::<f64>() {
                    if f.is_finite() { json!(f) } else { json!(raw) }
                } else {
                    json!(raw)
                };
                m.insert(headers_active[idx].clone(), val);
            }
            Value::Object(m)
        })
        .collect();

    // Write out/extracted.csv and out/summary.csv unless inspect_only.
    if !inspect_only {
        let mut extracted = String::new();
        extracted.push_str(&selected_names.iter().map(|s| csv_escape(s)).collect::<Vec<_>>().join(","));
        extracted.push('\n');
        for (_, row) in &matched {
            let line: Vec<String> = selected_indices.iter().map(|&idx| csv_escape(row.get(idx).map(String::as_str).unwrap_or(""))).collect();
            extracted.push_str(&line.join(","));
            extracted.push('\n');
        }
        let _ = std::fs::write(out("extracted.csv"), extracted);
    }
    let _ = std::fs::write(out("summary.csv"), summary_csv);

    let alerts_json: Vec<Value> = scoped_alerts
        .iter()
        .take(50)
        .map(|a| {
            json!({
                "cell": a.cell,
                "row": a.row,
                "col": a.col,
                "font": a.font,
                "raw": a.raw,
                "display": a.display,
                "note": "Font-blind parsers read raw XML bytes without applying the Symbol font run",
            })
        })
        .collect();

    let mut out_map = Map::new();
    out_map.insert("format".into(), json!(loaded.format));
    out_map.insert("sheets".into(), json!(loaded.sheets));
    out_map.insert("sheet".into(), match loaded.sheet_name { Some(s) => json!(s), None => Value::Null });
    out_map.insert("header_row".into(), json!(header_row.source_row));
    out_map.insert("row_count_total".into(), json!(total_data_rows));
    out_map.insert("row_count_matched".into(), json!(matched.len()));
    out_map.insert("column_count".into(), json!(selected_names.len()));
    out_map.insert("columns".into(), json!(selected_names));
    out_map.insert("column_meta".into(), Value::Array(col_meta));
    out_map.insert("headers_raw".into(), json!(headers_raw));
    out_map.insert("headers_display".into(), json!(headers_disp));
    out_map.insert("font_run_alerts_count".into(), json!(scoped_alerts.len()));
    out_map.insert("font_run_alerts".into(), Value::Array(alerts_json));
    out_map.insert("numeric_summary".into(), Value::Object(numeric_summary));
    out_map.insert("aggregates".into(), aggregates_out);
    if !crosstab_out.is_null() {
        out_map.insert("contingency_table".into(), crosstab_out["table"].clone());
        out_map.insert("crosstab".into(), crosstab_out);
    } else {
        out_map.insert("contingency_table".into(), Value::Null);
        out_map.insert("crosstab".into(), Value::Null);
    }
    out_map.insert("preview_rows".into(), Value::Array(preview_rows));
    out_map.insert("warnings".into(), json!(warnings));
    let headline = format!(
        "{} ({} rows matched of {}, {} cols, {} font-run alert(s))",
        loaded.format.to_uppercase(),
        matched.len(),
        total_data_rows,
        selected_names.len(),
        scoped_alerts.len()
    );
    out_map.insert("summary".into(), json!(headline));
    done(Value::Object(out_map))
}
