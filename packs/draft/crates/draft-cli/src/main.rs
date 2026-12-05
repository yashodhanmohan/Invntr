#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

fn main() {
    // The same maths on every machine: keep the portable definitions of sin, exp, pow and the rest.
    std::hint::black_box(bench_portable_math::anchor());
    // A copy of this program started to read or write a DWG file does only that.
    if let Some(code) = bench_draft_io::dwg_worker::serve_if_asked() {
        std::process::exit(code);
    }
    bench_draft_io::dwg_worker::use_own_worker();
    // `args_os`, not `args`: a non-Unicode argument (a Latin-1 file name on Linux) must be
    // reported as an error, not panic before anything is printed.
    let code = bench_draft_cli::run(std::env::args_os().skip(1), &mut std::io::stdout(), &mut std::io::stderr());
    std::process::exit(code);
}
