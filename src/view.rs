//! The one page a human reads: instruments and their admission, then the journal, newest first,
//! with every PNG a run produced inlined. A static file; no server.

use crate::instrument::scan;
use crate::lab::{base64, Admission, Lab};
use anyhow::Result;
use serde_json::Value;
use std::fmt::Write;
use std::path::PathBuf;

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn fmt(v: &Value) -> String {
    match v {
        Value::Number(n) => {
            let x = n.as_f64().unwrap_or(0.0);
            if n.is_i64() || (x.abs() >= 1e-3 && x.abs() < 1e6) {
                format!("{}", (x * 1e6).round() / 1e6)
            } else {
                format!("{x:.4e}")
            }
        }
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn kv_table(v: &Value) -> String {
    let mut s = String::from("<table class=kv>");
    for (k, x) in v.as_object().into_iter().flatten() {
        let _ = write!(s, "<tr><td>{}</td><td>{}</td></tr>", esc(k), esc(&fmt(x)));
    }
    s + "</table>"
}

pub fn write(lab: &Lab) -> Result<PathBuf> {
    let (good, bad) = scan(&lab.instruments);
    let register = lab.register()?;
    let journal = lab.journal()?;
    let mut h = String::new();
    h += r#"<!doctype html><html lang=en><head><meta charset=utf-8><meta name=viewport content="width=device-width,initial-scale=1"><title>Invntr lab journal</title><style>
:root{--bg:#f7f6f2;--card:#fff;--ink:#1c1c1a;--mute:#6b6a64;--line:#e3e1da;--ok:#1f7a4d;--bad:#b3261e;--warn:#8a5a00;--chip:#efede6}
@media (prefers-color-scheme:dark){:root:not([data-theme=light]){--bg:#141413;--card:#1e1e1c;--ink:#ecebe6;--mute:#9b9a93;--line:#33322f;--ok:#5cc58f;--bad:#f2867e;--warn:#e0b45a;--chip:#2a2a27}}
:root[data-theme=dark]{--bg:#141413;--card:#1e1e1c;--ink:#ecebe6;--mute:#9b9a93;--line:#33322f;--ok:#5cc58f;--bad:#f2867e;--warn:#e0b45a;--chip:#2a2a27}
*{box-sizing:border-box}body{margin:0;background:var(--bg);color:var(--ink);font:15px/1.5 ui-sans-serif,system-ui,-apple-system,sans-serif}
main{max-width:980px;margin:0 auto;padding:24px 16px 64px}h1{font-size:22px;margin:0 0 4px}h2{font-size:15px;text-transform:uppercase;letter-spacing:.06em;color:var(--mute);margin:32px 0 10px}
.sub{color:var(--mute);margin:0 0 8px}.card{background:var(--card);border:1px solid var(--line);border-radius:10px;padding:14px 16px;margin:0 0 12px;overflow-wrap:anywhere}
.row{display:flex;flex-wrap:wrap;gap:8px;align-items:baseline}.id{font:600 14px ui-monospace,monospace}.chip{background:var(--chip);border-radius:99px;padding:1px 9px;font-size:12px;color:var(--mute)}
.ok{color:var(--ok)}.bad{color:var(--bad)}.warn{color:var(--warn)}.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(260px,1fr));gap:12px;margin-top:8px}
table.kv{border-collapse:collapse;font-size:13px;width:100%}table.kv td{border-top:1px solid var(--line);padding:3px 8px 3px 0;vertical-align:top}table.kv td:first-child{color:var(--mute);width:45%}
img{max-width:100%;border-radius:6px;border:1px solid var(--line);margin-top:10px;background:#fff}.err{font-size:13px;margin-top:6px}code{font:12px ui-monospace,monospace}
</style></head><body><main><h1>Invntr</h1><p class=sub>The lab an AI operates. Instruments are plugins; every run is journalled and can be replayed.</p><h2>Instruments</h2><div class=grid>"#;
    for i in &good {
        let fingerprint = i.hash().map_err(|e| format!("{e:#}"));
        let st = match register.judge(&i.name, fingerprint.as_deref().map_err(String::clone)) {
            Admission::Admitted => "<span class=ok>admitted</span>",
            Admission::Changed { .. } | Admission::Unhashable(_) => "<span class=warn>changed since selftest</span>",
            Admission::NotAdmitted => "<span class=bad>not admitted</span>",
        };
        let hash = fingerprint.unwrap_or_else(|_| "unbuilt-------".into());
        let _ = write!(h, "<div class=card><div class=row><span class=id>{}</span><span class=chip>v{}</span>{st}</div><div class=sub>{}</div><code>{}</code></div>", esc(&i.name), esc(&i.version()), esc(&i.summary()), &hash[..12]);
    }
    for b in &bad {
        let _ = write!(h, "<div class=card><div class=row><span class=id>{}</span><span class=bad>broken</span></div><div class=err>{}</div></div>", esc(&b.folder), esc(&b.error));
    }
    let ok = journal.iter().filter(|r| r["status"] == "ok").count();
    let _ = write!(h, "</div><h2>Journal: {} runs, {} ok</h2>", journal.len(), ok);
    for r in journal.iter().rev() {
        let status = r["status"].as_str().unwrap_or("");
        let cls = if status == "ok" { "ok" } else { "bad" };
        let parent = r["parent"].as_str().map(|p| format!("<span class=chip>replay of {p}</span>")).unwrap_or_default();
        let _ = write!(
            h,
            "<div class=card><div class=row><span class=id>{}</span><b>{}</b><span class={cls}>{}</span><span class=chip>{}</span>{parent}<span class=chip>{} s</span></div>",
            esc(r["id"].as_str().unwrap_or("")), esc(r["instrument"].as_str().unwrap_or("")), esc(status), esc(r["kind"].as_str().unwrap_or("")), fmt(&r["duration_s"])
        );
        if let Some(e) = r["error"].as_str() {
            let hint = r["hint"].as_str().map(|x| format!(" <span class=sub>Hint: {}</span>", esc(x))).unwrap_or_default();
            let _ = write!(h, "<div class=\"err bad\">{}{hint}</div>", esc(e));
        }
        let _ = write!(h, "<div class=grid><div><div class=sub>Inputs</div>{}</div>", kv_table(&r["inputs"]));
        if r["values"].is_object() {
            let _ = write!(h, "<div><div class=sub>Readings</div>{}</div>", kv_table(&r["values"]));
        }
        h += "</div>";
        for (name, hash) in r["files"].as_object().into_iter().flatten() {
            if name.ends_with(".png") {
                if let Ok(b) = std::fs::read(lab.object(hash.as_str().unwrap_or(""))) {
                    let _ = write!(h, "<img alt=\"{}\" src=\"data:image/png;base64,{}\">", esc(name), base64(&b));
                }
            } else {
                let _ = write!(h, "<span class=chip>{}</span> ", esc(name));
            }
        }
        h += "</div>";
    }
    h += "</main></body></html>";
    let path = lab.root.join("view.html");
    std::fs::write(&path, h)?;
    Ok(path)
}
