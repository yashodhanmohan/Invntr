//! Every manifest text before and after typesetting, where it changed: cargo run --example typeset_corpus <instruments dir>
fn main() {
    let dir = std::env::args().nth(1).unwrap();
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let Ok(t) = std::fs::read_to_string(e.path().join("instrument.json")) else { continue };
        let m: serde_json::Value = serde_json::from_str(&t).unwrap();
        let mut texts = vec![m["summary"].as_str().unwrap_or("").to_string()];
        for (_, p) in m["inputs"]["properties"].as_object().into_iter().flatten() {
            texts.push(p["description"].as_str().unwrap_or("").to_string());
        }
        for c in m["selftest"].as_array().into_iter().flatten() {
            texts.push(c["name"].as_str().unwrap_or("").to_string());
        }
        for t in texts {
            for w in t.split(|c: char| c == ';' || c == ',') {
                let p = invntr_registry_core::typeset::plain(w);
                if p != w {
                    println!("{}\n  {}\n  {}", e.file_name().to_string_lossy(), w.trim(), p.trim());
                }
            }
        }
    }
}
