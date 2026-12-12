//! A package is a gzip tar of ONE instrument folder. Reading it is where a hostile upload is met
//! first, so this reads in memory, never touches a disk, and refuses: links, devices, absolute or
//! escaping paths, more than one top folder, and anything over the limits.
//!
//! Gzip and tar are read and written here directly (a few hundred lines), so the same code runs in
//! a Cloudflare Worker, which has no file system for the usual crates to lean on.

use crate::fingerprint::{compiled_python, skipped};
use crate::{Files, Refusal, Result};

pub const MAX_ARCHIVE_BYTES: usize = 50 * 1024 * 1024;
pub const MAX_UNPACKED_BYTES: usize = 200 * 1024 * 1024;
pub const MAX_FILES: usize = 500;
pub const MAX_FILE_BYTES: usize = 25 * 1024 * 1024;

/// Unpack a package: `(instrument name, files)`. Compiled Python in any spelling (`*.pyc`, `*.pyo`,
/// anything under a `__pycache__` folder, whatever the case) is refused, not dropped (issue #42):
/// a package holds only source a reviewer can read. `.DS_Store` files are dropped.
pub fn read(data: &[u8]) -> Result<(String, Files)> {
    check_size(data)?;
    read_tar(&gunzip(data)?)
}

/// The archive size limit, checked before anything is unpacked.
pub fn check_size(data: &[u8]) -> Result<()> {
    if data.len() > MAX_ARCHIVE_BYTES {
        return Err(Refusal::new(format!("the archive is {} bytes; the limit is {MAX_ARCHIVE_BYTES}", data.len())));
    }
    Ok(())
}

/// Unpack an already-decompressed tar (a Worker decompresses with the platform's own gzip, capped
/// at [`MAX_UNPACKED_BYTES`]). The same refusals as [`read`].
pub fn read_tar(tar: &[u8]) -> Result<(String, Files)> {
    if tar.len() > MAX_UNPACKED_BYTES {
        return Err(Refusal::new(format!("the archive unpacks to more than {MAX_UNPACKED_BYTES} bytes")));
    }
    let mut files = Files::new();
    let mut tops = std::collections::BTreeSet::new();
    let mut pax_path: Option<String> = None;
    let mut long_name: Option<String> = None;
    let mut at = 0usize;
    loop {
        let block = tar.get(at..at + 512).ok_or_else(|| Refusal::new("the tar archive ends in the middle of an entry"))?;
        if block.iter().all(|&b| b == 0) {
            break;
        }
        check_header_sum(block)?;
        let size = octal(&block[124..136]).ok_or_else(|| Refusal::new("a tar entry has an unreadable size"))? as usize;
        let typeflag = block[156];
        let body_at = at + 512;
        let body = tar.get(body_at..body_at + size).ok_or_else(|| Refusal::new("the tar archive ends in the middle of a file"))?;
        at = body_at + size.div_ceil(512) * 512;
        match typeflag {
            b'x' => {
                pax_path = pax_records(body)?.into_iter().find(|(k, _)| k == "path").map(|(_, v)| v);
                continue;
            }
            b'g' => continue,
            b'L' => {
                long_name = Some(String::from_utf8_lossy(body).trim_end_matches('\0').to_string());
                continue;
            }
            _ => {}
        }
        let name = pax_path.take().or_else(|| long_name.take()).unwrap_or_else(|| ustar_name(block));
        match typeflag {
            b'1' | b'2' => return Err(Refusal::new(format!("archive entry {name:?} is a link; links are not accepted"))),
            b'0' | 0 | b'5' => {}
            _ => return Err(Refusal::new(format!("archive entry {name:?} is not a plain file or folder"))),
        }
        let parts = safe_parts(&name)?;
        if parts.is_empty() {
            continue;
        }
        tops.insert(parts[0].clone());
        if typeflag == b'5' || name.ends_with('/') {
            continue;
        }
        if parts.len() < 2 {
            return Err(Refusal::new(format!("archive entry {name:?} sits outside the instrument folder"))
                .hint("put everything under one folder named after the instrument"));
        }
        if size > MAX_FILE_BYTES {
            return Err(Refusal::new(format!("{name} is {size} bytes; the limit per file is {MAX_FILE_BYTES}")));
        }
        let rel = parts[1..].join("/");
        if compiled_python(&rel) {
            return Err(Refusal::new(format!("{rel} is compiled Python; a package holds only source that a reviewer can read"))
                .hint("delete compiled Python (*.pyc, __pycache__ folders) from the folder and package it again"));
        }
        if skipped(&rel) {
            continue;
        }
        if files.insert(rel.clone(), body.to_vec()).is_some() {
            return Err(Refusal::new(format!("{rel} appears twice in the archive")));
        }
        if files.len() > MAX_FILES {
            return Err(Refusal::new(format!("more than {MAX_FILES} files")));
        }
    }
    if tops.len() != 1 {
        let found: Vec<&str> = tops.iter().map(|s| s.as_str()).collect();
        return Err(Refusal::new(format!("the archive must hold exactly one top folder, found {}", if found.is_empty() { "none".into() } else { found.join(", ") })));
    }
    Ok((tops.into_iter().next().unwrap(), files))
}

/// A deterministic package: sorted entries, zero times and owners, no compression timestamp. The
/// same files always give the same bytes, so the archive's hash is stable too.
pub fn write(name: &str, files: &Files) -> Vec<u8> {
    let mut tar = Vec::new();
    for (rel, body) in files {
        let path = format!("{name}/{rel}");
        if path.len() > 100 {
            let rec = pax_record("path", &path);
            tar.extend(header(&format!("PaxHeader/{}", &rel[rel.len().saturating_sub(80)..]), rec.len(), b'x', 0o644));
            tar.extend(&rec);
            pad(&mut tar);
        }
        tar.extend(header(&path, body.len(), b'0', 0o644));
        tar.extend(body);
        pad(&mut tar);
    }
    tar.extend([0u8; 1024]);
    gzip(&tar)
}

/// Path components of an entry, refusing absolute paths and `..`.
fn safe_parts(name: &str) -> Result<Vec<String>> {
    if name.starts_with('/') || name.contains('\\') || name.contains('\0') {
        return Err(Refusal::new(format!("archive entry {name:?} is absolute or leaves the folder")));
    }
    let mut parts = vec![];
    for p in name.split('/') {
        match p {
            "" | "." => continue,
            ".." => return Err(Refusal::new(format!("archive entry {name:?} is absolute or leaves the folder"))),
            _ => parts.push(p.to_string()),
        }
    }
    Ok(parts)
}

fn ustar_name(block: &[u8]) -> String {
    let cstr = |b: &[u8]| String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]).to_string();
    let name = cstr(&block[0..100]);
    let prefix = if &block[257..262] == b"ustar" { cstr(&block[345..500]) } else { String::new() };
    if prefix.is_empty() { name } else { format!("{prefix}/{name}") }
}

fn octal(field: &[u8]) -> Option<u64> {
    if field.first().is_some_and(|b| b & 0x80 != 0) {
        return None; // base-256 sizes are for files far over the limits
    }
    let s: String = field.iter().take_while(|&&b| b != 0).map(|&b| b as char).collect();
    let s = s.trim();
    if s.is_empty() { Some(0) } else { u64::from_str_radix(s, 8).ok() }
}

fn check_header_sum(block: &[u8]) -> Result<()> {
    let want = octal(&block[148..156]).ok_or_else(|| Refusal::new("a tar header has an unreadable checksum"))?;
    let got: u64 = block.iter().enumerate().map(|(i, &b)| if (148..156).contains(&i) { 32 } else { b as u64 }).sum();
    if want != got {
        return Err(Refusal::new("a tar header's checksum is wrong: the archive is damaged"));
    }
    Ok(())
}

fn pax_records(body: &[u8]) -> Result<Vec<(String, String)>> {
    let mut out = vec![];
    let mut rest = body;
    while !rest.is_empty() {
        let sp = rest.iter().position(|&b| b == b' ').ok_or_else(|| Refusal::new("a PAX header is malformed"))?;
        let len: usize = std::str::from_utf8(&rest[..sp]).ok().and_then(|s| s.parse().ok()).ok_or_else(|| Refusal::new("a PAX header is malformed"))?;
        if len <= sp || len > rest.len() {
            return Err(Refusal::new("a PAX header is malformed"));
        }
        let rec = String::from_utf8_lossy(&rest[sp + 1..len]).trim_end_matches('\n').to_string();
        if let Some((k, v)) = rec.split_once('=') {
            out.push((k.to_string(), v.to_string()));
        }
        rest = &rest[len..];
    }
    Ok(out)
}

fn pax_record(key: &str, value: &str) -> Vec<u8> {
    let body = format!(" {key}={value}\n");
    let mut n = body.len() + 1;
    while format!("{n}{body}").len() != n {
        n += 1;
    }
    format!("{n}{body}").into_bytes()
}

fn header(path: &str, size: usize, typeflag: u8, mode: u32) -> [u8; 512] {
    let mut h = [0u8; 512];
    let name = path.as_bytes();
    let n = name.len().min(100);
    h[..n].copy_from_slice(&name[..n]);
    let put = |h: &mut [u8; 512], at: usize, width: usize, v: u64| {
        let s = format!("{v:0w$o}\0", w = width - 1);
        h[at..at + width].copy_from_slice(s.as_bytes());
    };
    put(&mut h, 100, 8, mode as u64);
    put(&mut h, 108, 8, 0);
    put(&mut h, 116, 8, 0);
    put(&mut h, 124, 12, size as u64);
    put(&mut h, 136, 12, 0);
    h[156] = typeflag;
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    h[148..156].copy_from_slice(b"        ");
    let sum: u64 = h.iter().map(|&b| b as u64).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    h
}

fn pad(tar: &mut Vec<u8>) {
    let r = tar.len() % 512;
    if r != 0 {
        tar.extend(std::iter::repeat_n(0u8, 512 - r));
    }
}

// ---- gzip (RFC 1952) around miniz_oxide's raw deflate

fn gunzip(data: &[u8]) -> Result<Vec<u8>> {
    let bad = || Refusal::new("not a gzip tar archive").hint("make it with: tar czf pkg.tar.gz <name>/");
    if data.len() < 18 || data[0] != 0x1f || data[1] != 0x8b || data[2] != 8 {
        return Err(bad());
    }
    let flags = data[3];
    let mut at = 10;
    if flags & 4 != 0 {
        let xlen = *data.get(at).ok_or_else(bad)? as usize | (*data.get(at + 1).ok_or_else(bad)? as usize) << 8;
        at += 2 + xlen;
    }
    for bit in [8u8, 16] {
        if flags & bit != 0 {
            at += data.get(at..).ok_or_else(bad)?.iter().position(|&b| b == 0).ok_or_else(bad)? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    let body = data.get(at..data.len() - 8).ok_or_else(bad)?;
    let out = miniz_oxide::inflate::decompress_to_vec_with_limit(body, MAX_UNPACKED_BYTES)
        .map_err(|_| Refusal::new(format!("the archive does not unpack cleanly, or unpacks to more than {MAX_UNPACKED_BYTES} bytes")))?;
    let trailer = &data[data.len() - 8..];
    let crc = u32::from_le_bytes(trailer[0..4].try_into().unwrap());
    let len = u32::from_le_bytes(trailer[4..8].try_into().unwrap());
    if crc32(&out) != crc || out.len() as u32 != len {
        return Err(Refusal::new("the archive's checksum is wrong: it is damaged or truncated"));
    }
    Ok(out)
}

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 2, 255];
    out.extend(miniz_oxide::deflate::compress_to_vec(data, 9));
    out.extend(crc32(data).to_le_bytes());
    out.extend((data.len() as u32).to_le_bytes());
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, t) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
        *t = c;
    }
    let mut c = !0u32;
    for &b in data {
        c = table[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8);
    }
    !c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(list: &[(&str, &str)]) -> Files {
        list.iter().map(|(p, b)| (p.to_string(), b.as_bytes().to_vec())).collect()
    }

    /// A raw tar with one entry of the given type and name, gzipped: for building hostile archives.
    fn hostile(name: &str, typeflag: u8, body: &[u8]) -> Vec<u8> {
        let mut tar = header(name, body.len(), typeflag, 0o644).to_vec();
        tar.extend(body);
        pad(&mut tar);
        tar.extend([0u8; 1024]);
        gzip(&tar)
    }

    #[test]
    fn round_trip_is_exact_and_deterministic() {
        let long = format!("data/{}/table.csv", "deep".repeat(30));
        let f = files(&[("instrument.json", "{\"name\":\"pendulum\"}"), ("run.py", "print(1)\n"), (long.as_str(), "a,b\n1,2\n")]);
        let a = write("pendulum", &f);
        assert_eq!(a, write("pendulum", &f), "same files, same bytes");
        let (name, back) = read(&a).unwrap();
        assert_eq!(name, "pendulum");
        assert_eq!(back, f);
    }

    /// Issue #42: compiled Python is refused wherever it sits and however it is spelled; `.DS_Store`
    /// files are still dropped.
    #[test]
    fn compiled_python_is_refused_and_finder_files_dropped() {
        let f = files(&[("run.py", "x"), (".DS_Store", "finder"), ("pkg/.DS_Store", "finder")]);
        assert_eq!(read(&write("p", &f)).unwrap().1.keys().collect::<Vec<_>>(), vec!["run.py"]);
        for bad in ["helper.pyc", "lib/deep/x.pyc", "pkg/__pycache__/m.cpython-312.pyc", "__pycache__/notes.txt", "helper.PYC", "__PYCACHE__/helper.cpython-313.PYC", "x.pyo", "a/x.pyc/b.txt"] {
            let f = files(&[("run.py", "x"), (bad, "b")]);
            let e = read(&write("p", &f)).unwrap_err();
            assert!(e.error.contains(bad) && e.error.contains("compiled Python"), "{bad}: {}", e.error);
        }
    }

    #[test]
    fn hostile_archives_are_refused() {
        assert!(read(&hostile("p/../../etc/passwd", b'0', b"x")).unwrap_err().error.contains("leaves the folder"));
        assert!(read(&hostile("/p/run.py", b'0', b"x")).unwrap_err().error.contains("absolute"));
        assert!(read(&hostile("p/link", b'2', b"")).unwrap_err().error.contains("link"));
        assert!(read(&hostile("p/hard", b'1', b"")).unwrap_err().error.contains("link"));
        assert!(read(&hostile("p/dev", b'3', b"")).unwrap_err().error.contains("not a plain file"));
        assert!(read(&hostile("loose.py", b'0', b"x")).unwrap_err().error.contains("outside the instrument folder"));
        assert!(read(b"not gzip at all, not even close").unwrap_err().error.contains("gzip"));
        let mut two = write("a", &files(&[("x", "1")]));
        two = {
            let mut t = gunzip(&two).unwrap();
            t.truncate(t.len() - 1024);
            let mut more = gunzip(&write("b", &files(&[("y", "2")]))).unwrap();
            t.append(&mut more);
            gzip(&t)
        };
        assert!(read(&two).unwrap_err().error.contains("exactly one top folder"));
    }

    #[test]
    fn damaged_archives_are_refused() {
        let mut a = write("p", &files(&[("run.py", "print(1)\n")]));
        let n = a.len();
        a[n - 5] ^= 0xff;
        assert!(read(&a).is_err());
    }
}
