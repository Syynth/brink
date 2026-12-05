//! A synthetic ink project for the layout bench (decision log 2026-12-03,
//! "Large-project layout is held to a recorded budget on a synthetic
//! project"; `docs/gpui-measured-layout-spec.md` §4).
//!
//! Seeded, so every run writes the same project byte for byte, and made of
//! invented words, so no real project's text is in the repo. Its shape is a
//! story's: knots of prose lines of every length (enough of them long that
//! the manuscript wraps), choices, and diverts that resolve, so analysis
//! has a real project to read rather than a wall of errors.
//!
//! Std only: the harness's bench test and `examples/synthetic_project.rs`
//! (which writes one to disk for the real app) share this file.

use std::fmt::Write as _;
use std::path::Path;

/// The size the budget is set on: 1,000 files, 500,000 lines.
pub const BENCH_FILES: usize = 1_000;
pub const BENCH_LINES: usize = 500_000;

/// splitmix64: small, fast, and the same everywhere.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number in `0..n`.
    fn below(&mut self, n: usize) -> usize {
        // The modulo bias is irrelevant at these sizes.
        usize::try_from(self.next() % n as u64).unwrap_or(0)
    }
}

const ONSETS: &[&str] = &[
    "b", "d", "f", "g", "k", "l", "m", "n", "p", "r", "s", "t", "v", "z", "br", "dr", "th", "sh",
    "kl", "st",
];
const VOWELS: &[&str] = &["a", "e", "i", "o", "u", "ae", "io", "ou"];
const CODAS: &[&str] = &["", "", "", "n", "r", "l", "s", "th", "m"];

/// An invented word of one to three syllables.
fn word(rng: &mut Rng) -> String {
    let mut w = String::new();
    for _ in 0..=rng.below(3) {
        w.push_str(ONSETS[rng.below(ONSETS.len())]);
        w.push_str(VOWELS[rng.below(VOWELS.len())]);
        w.push_str(CODAS[rng.below(CODAS.len())]);
    }
    w
}

/// A sentence of `words` invented words.
fn sentence(rng: &mut Rng, words: usize) -> String {
    let mut s = String::new();
    for i in 0..words {
        if i > 0 {
            s.push(' ');
        }
        let w = word(rng);
        if i == 0 {
            let mut chars = w.chars();
            if let Some(first) = chars.next() {
                s.extend(first.to_uppercase());
                s.push_str(chars.as_str());
            }
        } else {
            s.push_str(&w);
        }
    }
    s.push('.');
    s
}

/// One prose line. Most are a sentence or two; about one in four runs to
/// a paragraph long enough to wrap two or three times in the column.
fn prose_line(rng: &mut Rng) -> String {
    let sentences = match rng.below(8) {
        0 | 1 => 4 + rng.below(4),
        2..=5 => 1 + rng.below(2),
        _ => 1,
    };
    (0..sentences)
        .map(|_| {
            let words = 3 + rng.below(12);
            sentence(rng, words)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The text of file `ix`, `lines` lines long (to within the last knot's
/// closing line). Knot names carry the file's index, so they are unique
/// across the project.
fn file_text(rng: &mut Rng, ix: usize, lines: usize) -> String {
    let mut text = String::new();
    let mut written = 0;
    let mut knot = 0;
    if ix == 0 {
        text.push_str("-> f0_k0\n");
        written += 1;
    }
    while written < lines {
        let name = format!("f{ix}_k{knot}");
        let _ = writeln!(text, "=== {name} ===");
        written += 1;
        let body = (20 + rng.below(60)).min(lines.saturating_sub(written).max(2));
        let mut i = 0;
        while i + 1 < body {
            match rng.below(12) {
                0 if i + 3 < body => {
                    for _ in 0..2 {
                        let words = 2 + rng.below(4);
                        let _ = writeln!(text, "* [{}]", sentence(rng, words));
                        let _ = writeln!(text, "  {}", prose_line(rng));
                    }
                    let _ = writeln!(text, "- {}", prose_line(rng));
                    i += 5;
                }
                1 => {
                    text.push('\n');
                    i += 1;
                }
                _ => {
                    text.push_str(&prose_line(rng));
                    text.push('\n');
                    i += 1;
                }
            }
        }
        knot += 1;
        written += i + 1;
        // Each knot goes on to the next; the file's last ends the story.
        if written < lines {
            let _ = writeln!(text, "-> f{ix}_k{knot}");
        } else {
            text.push_str("-> END\n");
        }
    }
    text
}

/// Write a project of `files` files and about `lines` lines into `dir`
/// (which must exist): `brink.toml`, and `f0000.ink` onward. File lengths
/// vary from a tenth to nearly twice the mean. Answers the lines written.
pub fn write_project(dir: &Path, files: usize, lines: usize, seed: u64) -> std::io::Result<usize> {
    let mut rng = Rng(seed);
    let mean = lines / files.max(1);
    std::fs::write(dir.join("brink.toml"), "[project]\nentry = \"f0000.ink\"\n")?;
    let mut total = 0;
    for ix in 0..files {
        let count = mean / 10 + rng.below((mean * 9 / 5).max(1));
        let text = file_text(&mut rng, ix, count.max(4));
        total += text.lines().count();
        std::fs::write(dir.join(format!("f{ix:04}.ink")), text)?;
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_seed_writes_the_same_project() {
        let a = crate::harness::scratch_dir("synthetic_a");
        let b = crate::harness::scratch_dir("synthetic_b");
        let lines_a = write_project(&a, 5, 2_000, 7).expect("writing");
        let lines_b = write_project(&b, 5, 2_000, 7).expect("writing");
        assert_eq!(lines_a, lines_b);
        for ix in 0..5 {
            let name = format!("f{ix:04}.ink");
            let read = |dir: &Path| std::fs::read_to_string(dir.join(&name)).expect("reading");
            assert_eq!(read(&a), read(&b), "{name}");
        }
        // Near the asked-for size: the lengths are random about the mean.
        assert!((1_000..3_000).contains(&lines_a), "{lines_a}");
        let first = std::fs::read_to_string(a.join("f0000.ink")).expect("reading");
        assert!(first.starts_with("-> f0_k0\n=== f0_k0 ===\n"), "{first}");
        assert!(first.trim_end().ends_with("-> END"));
    }
}
