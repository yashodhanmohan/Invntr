//! Prebuilt instrument shelf: fetch verified precompiled instruments for this machine and
//! materialize them on demand into a lab without requiring Rust/Cargo to admit or run them.
//!
//! Layout under `$INVNTR_HOME/shelf/instruments/<name>/` (or `$INVNTR_SHELF`):
//! each folder is a closed, prebuilt instrument directory verified against its release `SHA256SUMS.txt`
//! and checked by [`Instrument::fingerprint`] before moving into a lab. Nothing is admitted
//! without running its known-answer selftest inside the local sandbox.

use crate::instrument::Instrument;
use crate::lab::{open_regular, read_regular, sha256_hex, Lab};
use anyhow::{bail, Context, Result};
use invntr_registry_core::manifest::valid_name;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const DEFAULT_REPO: &str = "yashodhanmohan/invntr";
const MAX_SHELF_TGZ_BYTES: usize = 128 * 1024 * 1024;
const MAX_SHELF_TAR_BYTES: usize = 512 * 1024 * 1024;

fn invntr_home() -> PathBuf {
    crate::setting("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".invntr"))
}

/// Directory containing prebuilt instrument folders.
pub fn shelf_dir() -> PathBuf {
    if let Some(s) = crate::setting("SHELF") {
        return PathBuf::from(s);
    }
    invntr_home().join("shelf").join("instruments")
}

/// Platform label used by release tarballs (`macos-arm64` or `linux-x86_64`).
pub fn platform_label() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some("macos-arm64"),
        ("linux", "x86_64") => Some("linux-x86_64"),
        _ => None,
    }
}

/// Sorted names of valid prebuilt instruments cached on the local shelf.
pub fn list_available() -> Vec<String> {
    let dir = shelf_dir();
    let Ok(rd) = fs::read_dir(&dir) else { return vec![] };
    let mut out = vec![];
    for entry in rd.flatten() {
        let Some(name) = entry.file_name().to_str().map(String::from) else { continue };
        if !valid_name(&name) {
            continue;
        }
        let p = entry.path();
        if p.is_dir() && p.join("instrument.json").is_file() {
            out.push(name);
        }
    }
    out.sort();
    out
}

/// Copies instrument `name` from the local prebuilt shelf into `lab.instruments` if it is not yet
/// present in the lab. Checks the session allowlist (`Lab::may`) BEFORE touching disk and verifies
/// the shelf copy is a closed, fingerprinted folder. Returns `Ok(true)` if materialized now.
pub fn materialize_if_missing(lab: &Lab, name: &str) -> Result<bool> {
    lab.may(name, "be installed from the local shelf")?;
    if !valid_name(name) {
        return Ok(false);
    }
    let dst = lab.instruments.join(name);
    if dst.exists() {
        return Ok(false);
    }
    let src = shelf_dir().join(name);
    if !src.join("instrument.json").is_file() {
        return Ok(false);
    }
    let inst = Instrument::load(&src)
        .with_context(|| format!("prebuilt shelf entry {name} is unreadable"))?;
    inst.fingerprint()
        .with_context(|| format!("prebuilt shelf entry {name} is not closed or unbuilt"))?;

    fs::create_dir_all(&lab.instruments)?;
    let tmp = lab.instruments.join(format!(".{name}.shelf.tmp.{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let copied = copy_closed_dir(&src, &tmp);
    if let Err(e) = copied {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, &dst) {
        let _ = fs::remove_dir_all(&tmp);
        if dst.exists() {
            return Ok(false);
        }
        return Err(e).with_context(|| format!("cannot place shelf instrument {name} into {}", dst.display()));
    }
    Ok(true)
}

/// When `cargo` is unavailable on this machine and a source-package instrument is unbuilt, seeds
/// its compiled program(s) from the local shelf ONLY when the shelf's source fingerprint matches
/// `inst.source_hash()` byte-for-byte. Returns `Ok(false)` when `cargo` IS installed so normal
/// source builds run untouched.
pub fn seed_prebuilt_if_no_cargo(inst: &Instrument) -> Result<bool> {
    if !inst.is_source_package() || inst.is_built() {
        return Ok(false);
    }
    // Only use prebuilt fallback when `cargo` genuinely cannot be launched (NotFound).
    match Command::new("cargo").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).output() {
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        _ => return Ok(false),
    }

    let src = shelf_dir().join(&inst.name);
    if !src.join("instrument.json").is_file() {
        return Ok(false);
    }
    let pre = Instrument::load(&src)?;
    if !pre.is_built() {
        return Ok(false);
    }
    if pre.fingerprint().is_err() {
        return Ok(false);
    }
    if pre.source_hash()? != inst.source_hash()? {
        return Ok(false);
    }
    let dst_bin = inst.dir.join("bin");
    fs::create_dir_all(&dst_bin)?;
    for prog in inst.built_programs() {
        let from = src.join("bin").join(&prog);
        let bytes = read_regular(&from)?;
        write_exec_file(&dst_bin.join(&prog), &bytes)?;
    }
    Ok(true)
}

fn copy_closed_dir(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    let mut entries: Vec<_> = fs::read_dir(src)?.collect::<std::result::Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let ft = entry.file_type()?;
        if ft.is_symlink() {
            bail!("shelf entry {} contains a symbolic link", entry.path().display());
        }
        let name = entry.file_name();
        let target = dst.join(&name);
        if ft.is_dir() {
            copy_closed_dir(&entry.path(), &target)?;
        } else if ft.is_file() {
            let bytes = read_regular(&entry.path())?;
            let in_bin = src.file_name().is_some_and(|n| n == "bin");
            let mut exec = in_bin;
            #[cfg(unix)]
            if !exec {
                use std::os::unix::fs::PermissionsExt;
                exec = open_regular(&entry.path())?.metadata()?.permissions().mode() & 0o111 != 0;
            }
            write_file_mode(&target, &bytes, exec)?;
        } else {
            bail!("shelf entry {} is {}", entry.path().display(), crate::lab::kind_of(&ft));
        }
    }
    Ok(())
}

fn write_exec_file(dst: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = dst.with_extension(format!("tmp.{}", std::process::id()));
    write_file_mode(&tmp, bytes, true)?;
    fs::rename(&tmp, dst)?;
    Ok(())
}

fn write_file_mode(dst: &Path, bytes: &[u8], exec: bool) -> Result<()> {
    let mut o = OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, if exec { 0o755 } else { 0o644 });
    let mut f = o.open(dst)?;
    f.write_all(bytes)?;
    #[cfg(unix)]
    if exec {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dst, fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(not(unix))]
    let _ = exec;
    Ok(())
}

/// CLI entrypoint for `invntr shelf <list|fetch|install>`.
pub fn cli(args: &[String], lab: Option<&Lab>) -> Result<Value> {
    let sub = args.first().map(String::as_str).unwrap_or("list");
    match sub {
        "list" => {
            let dir = shelf_dir();
            let names = list_available();
            Ok(json!({"shelf_dir": dir, "count": names.len(), "instruments": names}))
        }
        "fetch" => {
            let tag = args[1..].iter().find_map(|a| a.strip_prefix("--tag=")).unwrap_or("latest");
            let base = args[1..]
                .iter()
                .find_map(|a| a.strip_prefix("--base-url="))
                .map(String::from)
                .or_else(|| crate::setting("SHELF_BASE"))
                .unwrap_or_else(|| {
                    if tag == "latest" {
                        format!("https://github.com/{DEFAULT_REPO}/releases/latest/download")
                    } else {
                        format!("https://github.com/{DEFAULT_REPO}/releases/download/{tag}")
                    }
                });
            fetch_from_base(base.trim_end_matches('/'))
        }
        "install" => {
            let lab = lab.context("lab is required for shelf install")?;
            let all = args[1..].iter().any(|a| a == "--all");
            let names: Vec<String> = if all {
                list_available()
            } else {
                args[1..].iter().filter(|a| !a.starts_with("--")).cloned().collect()
            };
            if names.is_empty() {
                bail!("usage: invntr shelf install <name>... | --all");
            }
            let mut installed = vec![];
            let mut skipped = vec![];
            for name in &names {
                if materialize_if_missing(lab, name)? {
                    installed.push(name.clone());
                } else {
                    skipped.push(name.clone());
                }
            }
            Ok(json!({
                "shelf_dir": shelf_dir(),
                "instruments_dir": lab.instruments,
                "installed": installed,
                "already_present_or_missing": skipped,
                "next": "run 'invntr admit <name>' or 'invntr admit --all --summary' to verify selftests in your sandbox"
            }))
        }
        "--help" | "-h" | "help" => Ok(json!({
            "usage": "invntr shelf list | fetch [--tag=latest|vX.Y.Z] [--base-url=URL] | install <name>...|--all"
        })),
        other => bail!("unknown shelf subcommand {other:?} (expected list, fetch, or install)"),
    }
}

fn fetch_from_base(base: &str) -> Result<Value> {
    let label = platform_label().context("prebuilt shelves are only published for macOS arm64 and Linux x86-64")?;
    let asset = format!("invntr-shelf-{label}.tar.gz");
    let http = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(180))
        .max_idle_connections(0)
        .user_agent(concat!("invntr/", env!("CARGO_PKG_VERSION")))
        .build();

    let sums_text = String::from_utf8(http_get(&http, &format!("{base}/SHA256SUMS.txt"), 1024 * 1024)?)
        .context("SHA256SUMS.txt is not UTF-8")?;
    let expected = sums_text
        .lines()
        .find_map(|line| {
            let mut parts = line.split_whitespace();
            let digest = parts.next()?;
            let file = parts.next()?;
            (file == asset).then(|| digest.to_ascii_lowercase())
        })
        .with_context(|| format!("checksum entry missing for {asset} in {base}/SHA256SUMS.txt"))?;

    let bytes = http_get(&http, &format!("{base}/{asset}"), MAX_SHELF_TGZ_BYTES)?;
    let actual = sha256_hex(&bytes);
    if actual != expected {
        bail!("SHA-256 mismatch on {asset}: expected {expected}, got {actual}");
    }

    let entries = unpack_shelf_tar_gz(&bytes)?;
    let dest = shelf_dir();
    let parent = dest.parent().context("invalid shelf_dir")?;
    fs::create_dir_all(parent)?;
    let staging = parent.join(format!(".instruments.staging.{}", std::process::id()));
    let backup = parent.join(format!(".instruments.old.{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    let _ = fs::remove_dir_all(&backup);
    fs::create_dir_all(&staging)?;

    for (rel, (data, exec)) in &entries {
        let p = staging.join(rel);
        if let Some(par) = p.parent() {
            fs::create_dir_all(par)?;
        }
        write_file_mode(&p, data, *exec)?;
    }

    if dest.exists() {
        fs::rename(&dest, &backup)?;
    }
    if let Err(e) = fs::rename(&staging, &dest) {
        if backup.exists() {
            let _ = fs::rename(&backup, &dest);
        }
        let _ = fs::remove_dir_all(&staging);
        return Err(e.into());
    }
    let _ = fs::remove_dir_all(&backup);

    let names = list_available();
    Ok(json!({
        "fetched": asset,
        "from": base,
        "sha256": actual,
        "shelf_dir": dest,
        "count": names.len(),
        "instruments": names
    }))
}

fn http_get(agent: &ureq::Agent, url: &str, max_bytes: usize) -> Result<Vec<u8>> {
    let resp = agent.get(url).call().with_context(|| format!("GET {url} failed"))?;
    let mut out = vec![];
    resp.into_reader()
        .take((max_bytes + 1) as u64)
        .read_to_end(&mut out)?;
    if out.len() > max_bytes {
        bail!("{url} exceeded {max_bytes} byte limit");
    }
    Ok(out)
}

/// Safely extracts a verified `invntr-shelf-*.tar.gz` into a clean relative path map `(data, exec)`,
/// stripping a leading `instruments/` prefix if present, and refusing links, `..`, and non-regular entries.
fn unpack_shelf_tar_gz(data: &[u8]) -> Result<BTreeMap<String, (Vec<u8>, bool)>> {
    let tar = gunzip_shelf(data)?;
    let mut out = BTreeMap::new();
    let mut pax_path: Option<String> = None;
    let mut long_name: Option<String> = None;
    let mut at = 0usize;
    loop {
        let block = tar.get(at..at + 512).context("tar archive ends mid-header")?;
        if block.iter().all(|&b| b == 0) {
            break;
        }
        check_header_sum(block)?;
        let size = octal(&block[124..136]).context("tar entry has invalid size")? as usize;
        let mode = octal(&block[100..108]).unwrap_or(0o644) as u32;
        let typeflag = block[156];
        let body_at = at + 512;
        let body = tar.get(body_at..body_at + size).context("tar archive ends mid-file")?;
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
        let raw_name = pax_path.take().or_else(|| long_name.take()).unwrap_or_else(|| ustar_name(block));
        match typeflag {
            b'1' | b'2' => bail!("shelf archive contains a link ({raw_name:?})"),
            b'0' | 0 | b'5' => {}
            other => bail!("shelf archive entry {raw_name:?} has unsupported tar type {other}"),
        }
        if raw_name.starts_with('/') || raw_name.contains('\\') || raw_name.contains('\0') {
            bail!("shelf archive entry {raw_name:?} has an unsafe path");
        }
        let mut parts: Vec<&str> = vec![];
        for p in raw_name.split('/') {
            match p {
                "" | "." => continue,
                ".." => bail!("shelf archive entry {raw_name:?} escapes directory"),
                _ => parts.push(p),
            }
        }
        if parts.is_empty() || typeflag == b'5' || raw_name.ends_with('/') {
            continue;
        }
        if parts.first() == Some(&"instruments") {
            parts.remove(0);
        }
        if parts.len() < 2 {
            continue;
        }
        let rel = parts.join("/");
        let exec = parts.get(1) == Some(&"bin") || (mode & 0o111 != 0);
        out.insert(rel, (body.to_vec(), exec));
    }
    if out.is_empty() {
        bail!("shelf archive contained no instruments");
    }
    Ok(out)
}

fn gunzip_shelf(data: &[u8]) -> Result<Vec<u8>> {
    if data.len() < 18 || data[0] != 0x1f || data[1] != 0x8b || data[2] != 8 {
        bail!("shelf archive is not valid gzip");
    }
    let flags = data[3];
    let mut at = 10;
    if flags & 4 != 0 {
        let xlen = *data.get(at).context("bad gzip")? as usize | ((*data.get(at + 1).context("bad gzip")? as usize) << 8);
        at += 2 + xlen;
    }
    for bit in [8u8, 16] {
        if flags & bit != 0 {
            at += data.get(at..).context("bad gzip")?.iter().position(|&b| b == 0).context("bad gzip")? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    let body = data.get(at..data.len() - 8).context("truncated gzip")?;
    let out = miniz_oxide::inflate::decompress_to_vec_with_limit(body, MAX_SHELF_TAR_BYTES)
        .map_err(|_| anyhow::anyhow!("shelf archive failed gzip decompression or exceeded {MAX_SHELF_TAR_BYTES} bytes"))?;
    let trailer = &data[data.len() - 8..];
    let crc = u32::from_le_bytes(trailer[0..4].try_into().unwrap());
    let len = u32::from_le_bytes(trailer[4..8].try_into().unwrap());
    if crc32(&out) != crc || out.len() as u32 != len {
        bail!("shelf archive gzip CRC-32 mismatch");
    }
    Ok(out)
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

fn ustar_name(block: &[u8]) -> String {
    let cstr = |b: &[u8]| String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]).to_string();
    let name = cstr(&block[0..100]);
    let prefix = if block.get(257..262) == Some(b"ustar") { cstr(&block[345..500]) } else { String::new() };
    if prefix.is_empty() { name } else { format!("{prefix}/{name}") }
}

fn octal(field: &[u8]) -> Option<u64> {
    if field.first().is_some_and(|b| b & 0x80 != 0) {
        return None;
    }
    let s: String = field.iter().take_while(|&&b| b != 0).map(|&b| b as char).collect();
    let s = s.trim();
    if s.is_empty() { Some(0) } else { u64::from_str_radix(s, 8).ok() }
}

fn check_header_sum(block: &[u8]) -> Result<()> {
    let want = octal(&block[148..156]).context("tar header checksum missing")?;
    let got: u64 = block.iter().enumerate().map(|(i, &b)| if (148..156).contains(&i) { 32 } else { b as u64 }).sum();
    if want != got {
        bail!("tar header checksum mismatch");
    }
    Ok(())
}

fn pax_records(body: &[u8]) -> Result<Vec<(String, String)>> {
    let mut out = vec![];
    let mut rest = body;
    while !rest.is_empty() {
        let sp = rest.iter().position(|&b| b == b' ').context("malformed PAX header")?;
        let len: usize = std::str::from_utf8(&rest[..sp]).ok().and_then(|s| s.parse().ok()).context("malformed PAX length")?;
        if len <= sp || len > rest.len() {
            bail!("malformed PAX record");
        }
        let rec = String::from_utf8_lossy(&rest[sp + 1..len]).trim_end_matches('\n').to_string();
        if let Some((k, v)) = rec.split_once('=') {
            out.push((k.to_string(), v.to_string()));
        }
        rest = &rest[len..];
    }
    Ok(out)
}
