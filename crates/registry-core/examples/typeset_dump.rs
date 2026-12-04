//! Every manifest text and its typeset forms, one JSON line each (the site checks its port against this).
fn main() {
    let dir = std::env::args().nth(1).unwrap();
    for e in std::fs::read_dir(&dir).unwrap().flatten() {
        let Ok(t) = std::fs::read_to_string(e.path().join("instrument.json")) else { continue };
        let m: serde_json::Value = serde_json::from_str(&t).unwrap();
        let mut texts = vec![m["summary"].as_str().unwrap_or("").to_string()];
        for (_, p) in m["inputs"]["properties"].as_object().into_iter().flatten() {
            texts.push(p["description"].as_str().unwrap_or("").to_string());
            texts.push(p["unit"].as_str().unwrap_or("").to_string());
        }
        for c in m["selftest"].as_array().into_iter().flatten() {
            texts.push(c["name"].as_str().unwrap_or("").to_string());
        }
        for t in texts {
            use invntr_registry_core::typeset::*;
            println!("{}", serde_json::json!([t, plain(&t), html(&t), sentences(&t)]));
        }
    }
}
