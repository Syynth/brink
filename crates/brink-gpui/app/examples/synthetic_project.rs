//! Write the layout bench's synthetic project to disk, for timing the real
//! app (`docs/gpui-measured-layout-spec.md` §4):
//!
//! ```sh
//! cargo run --release --example synthetic_project -- /tmp/bench-project
//! BRINK_GPUI_LAYOUT_TRACE=1 ./target/release/brink-gpui /tmp/bench-project
//! ```
//!
//! Optional second and third arguments override the file and line counts
//! (1,000 and 500,000).

#[path = "../src/synthetic.rs"]
mod synthetic;

fn main() -> std::io::Result<()> {
    let mut args = std::env::args().skip(1);
    let Some(dir) = args.next().map(std::path::PathBuf::from) else {
        eprintln!("usage: synthetic_project <dir> [files] [lines]");
        std::process::exit(2);
    };
    let files = args
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or(synthetic::BENCH_FILES);
    let lines = args
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or(synthetic::BENCH_LINES);
    std::fs::create_dir_all(&dir)?;
    let written = synthetic::write_project(&dir, files, lines, 1)?;
    eprintln!("{files} files, {written} lines: {}", dir.display());
    Ok(())
}
