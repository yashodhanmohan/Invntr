//! bench-view: the Bench's window, and headless renders.
//!
//!   bench-view [--lab DIR] [--select RUN] [--screenshot OUT.png]   the window
//!              [--set path.to.input=JSON]... [--rerun]            change inputs and run again, as in the inspector
//!              [--highlight NAME] [--style studio|hologram]      pick a table row; the look (panels follow it)
//!              [--open SWEEP]...                                  show a sweep's members opened in the journal
//!              [--bench PATH]                                     the `bench` program (Run again, stale check);
//!                                                                 default $BENCH_BIN, else beside the window
//!              [--follow] [--follow-study NAME]                  follow the journal live: show each record as it
//!                                                                 lands (LIVE; a click or key pauses it a few s)
//!              [--present]                                        the recording look: hologram, a large ticker, no
//!                                                                 journal or debug text, 1280x720 unless --size
//!              [--size WxH] [--snap-dir DIR [--snap-every S]]    window size; a screenshot of the window every S s
//!   bench-view render SCENE.glb OUT.png [--view iso|front|top|...] [--azimuth A] [--elevation E] [--size WxH]
//!                                     [--style studio|hologram]

use bench_view::render::{Camera, Headless, Style};

fn arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn render(args: &[String]) -> Result<(), String> {
    let (src, out) = match (args.first(), args.get(1)) {
        (Some(s), Some(o)) => (s, o),
        _ => return Err("bench-view render SCENE.glb OUT.png [--style studio|hologram|gate] [--caption TEXT] [--plain] [--label-scale K] [--no-grain] [--view iso] [--azimuth A] [--elevation E] [--size WxH]".into()),
    };
    let bytes = std::fs::read(src).map_err(|e| format!("{src}: {e}"))?;
    let scene = bench_scene::Scene::from_glb(&bytes).map_err(|e| e.to_string())?;
    let mut cam = arg(args, "--view").and_then(Camera::preset).unwrap_or_default();
    if let Some(a) = arg(args, "--azimuth").and_then(|v| v.parse().ok()) {
        cam.azimuth = a;
    }
    if let Some(e) = arg(args, "--elevation").and_then(|v| v.parse().ok()) {
        cam.elevation = e;
    }
    let (w, h): (u32, u32) = arg(args, "--size").and_then(|s| s.split_once('x')).and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).unwrap_or((1200, 800));
    if let Some((lo, hi)) = scene.bounds() {
        if arg(args, "--distance").is_none() {
            cam.fit(lo, hi, w as f32 / h as f32);
        }
    }
    let mut gpu = Headless::new()?;
    gpu.renderer.caption = arg(args, "--caption").map(str::to_string);
    gpu.renderer.labels = !args.iter().any(|a| a == "--plain");
    gpu.renderer.grain = !args.iter().any(|a| a == "--no-grain");
    gpu.renderer.label_scale = arg(args, "--label-scale").and_then(|v| v.parse().ok()).unwrap_or(1.0);
    gpu.renderer.style = match arg(args, "--style") {
        Some(s) => Style::parse(s).ok_or_else(|| format!("unknown style {s}: studio, hologram or gate"))?,
        None => Style::Studio,
    };
    let px = gpu.render(&scene, &cam, w, h, [246, 246, 244])?;
    let img = image::RgbaImage::from_raw(w, h, px).ok_or("bad pixel buffer")?;
    img.save(out).map_err(|e| format!("{out}: {e}"))?;
    println!("{out}: {} triangles, unit {}", scene.triangle_count(), scene.unit);
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("render") => render(&args[1..]),
        _ => bench_view::app::run(&args),
    };
    if let Err(e) = r {
        eprintln!("bench-view: {e}");
        std::process::exit(1);
    }
}
