#![forbid(unsafe_code)]

use bench_core_instruments::{LineSeries, PALETTE, PlotLabels, write_line_plot_labeled};
use bench_protocol::{Request, done, fail, out};
use serde_json::{Map, Value, json};

fn parse_csv(text: &str, skip_rows: usize) -> (Vec<String>, Vec<Vec<String>>) {
    // A byte-order mark (spreadsheet exports write one) is not part of the first column's name.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = text.lines().skip(skip_rows).filter(|l| !l.trim().is_empty());
    let header: Vec<String> = lines
        .next()
        .map(|h| h.split(',').map(|s| s.trim().trim_matches('"').to_string()).collect())
        .unwrap_or_default();
    let rows: Vec<Vec<String>> = lines
        .map(|l| l.split(',').map(|s| s.trim().trim_matches('"').to_string()).collect())
        .collect();
    (header, rows)
}

fn col_idx(header: &[String], name: &str) -> Option<usize> {
    header.iter().position(|h| h == name)
}

fn extract_series(
    header: &[String],
    rows: &[Vec<String>],
    x_col: &str,
    ys: &[String],
    group: Option<&str>,
) -> Vec<(String, Vec<f64>, Vec<Vec<f64>>)> {
    let xi = col_idx(header, x_col).unwrap();
    let yis: Vec<usize> = ys.iter().map(|y| col_idx(header, y).unwrap()).collect();
    if let Some(gcol) = group {
        let gi = col_idx(header, gcol).unwrap();
        let mut order: Vec<String> = Vec::new();
        let mut xs_map: std::collections::HashMap<String, Vec<f64>> = std::collections::HashMap::new();
        let mut ys_map: std::collections::HashMap<String, Vec<Vec<f64>>> = std::collections::HashMap::new();
        for r in rows {
            if r.len() <= xi || r.len() <= gi { continue; }
            let g = r[gi].clone();
            if !xs_map.contains_key(&g) {
                order.push(g.clone());
                xs_map.insert(g.clone(), Vec::new());
                ys_map.insert(g.clone(), vec![Vec::new(); ys.len()]);
            }
            if let Ok(xv) = r[xi].parse::<f64>() {
                xs_map.get_mut(&g).unwrap().push(xv);
                let yv = ys_map.get_mut(&g).unwrap();
                for (k, &yi) in yis.iter().enumerate() {
                    yv[k].push(r.get(yi).and_then(|s| s.parse().ok()).unwrap_or(f64::NAN));
                }
            }
        }
        order
            .into_iter()
            .map(|g| {
                let xs = xs_map.remove(&g).unwrap();
                let yv = ys_map.remove(&g).unwrap();
                (g, xs, yv)
            })
            .collect()
    } else {
        let mut xs = Vec::new();
        let mut yv = vec![Vec::new(); ys.len()];
        for r in rows {
            if r.len() <= xi { continue; }
            if let Ok(xv) = r[xi].parse::<f64>() {
                xs.push(xv);
                for (k, &yi) in yis.iter().enumerate() {
                    yv[k].push(r.get(yi).and_then(|s| s.parse().ok()).unwrap_or(f64::NAN));
                }
            }
        }
        vec![(String::new(), xs, yv)]
    }
}

fn main() {
    let req = Request::read();
    let text = if let Some(p) = req.str("csv") {
        std::fs::read_to_string(p).unwrap_or_else(|e| fail(&format!("cannot read csv '{p}': {e}"), None))
    } else if let Some(d) = req.str("data") {
        d.to_string()
    } else {
        fail(
            "no data: pass csv (a file from an earlier run) or data (inline CSV text)",
            Some("for example csv=\"@r0003/deflection.csv\""),
        )
    };
    let skip_rows = req.inputs.get("skip_rows").and_then(Value::as_u64).unwrap_or(0) as usize;
    let (header, rows) = parse_csv(&text, skip_rows);
    if header.is_empty() {
        fail("empty CSV", None);
    }
    let x_col = req.str("x").unwrap_or(&header[0]).to_string();
    let group = req.str("group").filter(|s| !s.is_empty());
    let ys: Vec<String> = if let Some(y_str) = req.str("y") {
        y_str.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
    } else {
        header
            .iter()
            .filter(|c| *c != &x_col && group.map(|g| c.as_str() != g).unwrap_or(true))
            .cloned()
            .collect()
    };

    let mut missing = Vec::new();
    for c in std::iter::once(&x_col).chain(ys.iter()) {
        if col_idx(&header, c).is_none() {
            missing.push(c.clone());
        }
    }
    if let Some(g) = group {
        if col_idx(&header, g).is_none() {
            missing.push(g.to_string());
        }
    }
    if !missing.is_empty() {
        fail(
            &format!("no column {}; the CSV has: {}", missing.join(", "), header.join(", ")),
            Some("pick x and y from those columns"),
        );
    }

    let main_ser = extract_series(&header, &rows, &x_col, &ys, group);
    let mut plot_lines = Vec::new();
    let mut legend: Vec<(String, [u8; 3], bool)> = Vec::new();
    let main_prefix = req.str("label").filter(|s| !s.is_empty());
    for (i, (grp, xs, yv)) in main_ser.iter().enumerate() {
        for (j, yvals) in yv.iter().enumerate() {
            let k = (i * ys.len() + j) % PALETTE.len();
            let lname = match (main_prefix, grp.is_empty()) {
                (Some(p), true) if ys.len() == 1 => p.to_string(),
                (Some(p), true) => format!("{p}: {}", ys[j]),
                (Some(p), false) => format!("{p} ({grp})"),
                (None, true) => ys[j].clone(),
                (None, false) if ys.len() == 1 => grp.clone(),
                (None, false) => format!("{} ({grp})", ys[j]),
            };
            legend.push((lname, PALETTE[k], false));
            plot_lines.push(LineSeries {
                xs: xs.clone(),
                ys: yvals.clone(),
                color: PALETTE[k],
                dashed: false,
            });
        }
    }

    if let Some(op) = req.str("overlay_csv") {
        let otxt = std::fs::read_to_string(op).unwrap_or_else(|e| fail(&format!("cannot read overlay_csv: {e}"), None));
        let (oh, orows) = parse_csv(&otxt, skip_rows);
        for c in std::iter::once(&x_col).chain(ys.iter()).chain(group.map(String::from).as_ref()) {
            if col_idx(&oh, c).is_none() {
                fail(&format!("the overlay has no column {c}; it has: {}", oh.join(", ")), None);
            }
        }
        let over_ser = extract_series(&oh, &orows, &x_col, &ys, group);
        let over_prefix = req.str("overlay_label").filter(|s| !s.is_empty()).unwrap_or("overlay");
        for (grp, xs, yv) in over_ser {
            for (j, yvals) in yv.into_iter().enumerate() {
                let lname = if grp.is_empty() {
                    if ys.len() == 1 { over_prefix.to_string() } else { format!("{over_prefix}: {}", ys[j]) }
                } else {
                    format!("{over_prefix} ({grp})")
                };
                legend.push((lname, [20, 20, 20], true));
                plot_lines.push(LineSeries {
                    xs: xs.clone(),
                    ys: yvals,
                    color: [20, 20, 20],
                    dashed: true,
                });
            }
        }
    }

    let logy = req.bool("logy").unwrap_or(false);
    let labels = PlotLabels {
        title: req.str("title").filter(|s| !s.is_empty()).map(String::from),
        xlabel: req.str("xlabel").filter(|s| !s.is_empty()).map(String::from).or_else(|| Some(x_col.clone())),
        ylabel: req.str("ylabel").filter(|s| !s.is_empty()).map(String::from).or_else(|| Some(ys.join(", "))),
        legend,
    };
    write_line_plot_labeled(&out("plot.png"), 720, 420, &plot_lines, logy, Some(&labels));

    let mut values = Map::new();
    values.insert("points".into(), json!(rows.len()));
    values.insert("series".into(), json!(plot_lines.len()));
    let mut warnings: Vec<String> = Vec::new();
    let xi = col_idx(&header, &x_col).unwrap();
    let x_bad = rows
        .iter()
        .filter(|r| !r.get(xi).and_then(|s| s.parse::<f64>().ok()).is_some_and(f64::is_finite))
        .count();
    if x_bad > 0 {
        warnings.push(format!(
            "{x_bad} of {} data rows have no finite number in column {x_col}; they are counted in points but not drawn",
            rows.len()
        ));
    }
    for c in &ys {
        let ci = col_idx(&header, c).unwrap();
        let mut lo = f64::INFINITY;
        let mut hi = f64::NEG_INFINITY;
        let mut non_pos = 0usize;
        for r in &rows {
            // Only finite numbers count: text such as "inf" or "NaN" parses but is not a reading.
            if let Some(Ok(v)) = r.get(ci).map(|s| s.parse::<f64>()) {
                if v.is_finite() {
                    lo = lo.min(v);
                    hi = hi.max(v);
                    if v <= 0.0 {
                        non_pos += 1;
                    }
                }
            }
        }
        if logy && non_pos > 0 {
            warnings.push(format!(
                "column {c}: {non_pos} of its values are zero or negative and cannot be drawn on the log axis; {c}_min and {c}_max still include them"
            ));
        }
        values.insert(format!("{c}_min"), json!(lo));
        values.insert(format!("{c}_max"), json!(hi));
    }
    values.insert("warnings".into(), json!(warnings));
    done(Value::Object(values));
}
