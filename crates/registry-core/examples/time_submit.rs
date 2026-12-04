//! How long the Worker's submit work takes on a package folder: cargo run --release --example time_submit <folder>
use invntr_registry_core::*;
use std::time::Instant;
fn main() {
    let dir = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    let name = dir.file_name().unwrap().to_str().unwrap().to_string();
    let mut files = Files::new();
    fn walk(b: &std::path::Path, d: &std::path::Path, f: &mut Files) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() { walk(b, &p, f) } else { f.insert(p.strip_prefix(b).unwrap().to_string_lossy().into(), std::fs::read(&p).unwrap()); }
        }
    }
    walk(&dir, &dir, &mut files);
    let files = cargo::source_only(&files);
    let data = archive::write(&name, &files);
    let t = |label: &str, f: &mut dyn FnMut()| { let s = Instant::now(); for _ in 0..20 { f() } println!("{label:>14}: {:.2} ms", s.elapsed().as_secs_f64() * 1000.0 / 20.0); };
    t("archive::read", &mut || { archive::read(&data).unwrap(); });
    t("manifest", &mut || { manifest::check(&name, &files).unwrap(); });
    let m = manifest::check(&name, &files).unwrap();
    t("fingerprint", &mut || { fingerprint::instrument_hash(&files, &m, &Files::new()).unwrap(); });
    t("sha256 body", &mut || { sha256_hex(&data); });
    t("safety_flags", &mut || { manifest::safety_flags(&files); });
    t("challenges", &mut || { challenge::inputs(&m, 7, 2); });
    println!("archive {} bytes, {} files", data.len(), files.len());
}
