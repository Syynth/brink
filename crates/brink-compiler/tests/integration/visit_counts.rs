//! A knot counts its visits only if the story asks for them somewhere. Each
//! story here asks in a place that the compiler used to overlook, so that the
//! count read 0 (#3745). `tests/tier4-generated/count-in-*` has the ones in
//! plain ink.

// Integration-test convention across this directory: helpers outside
// `#[test]` fns are not covered by clippy.toml's test carve-out.
#![allow(clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use brink_compiler::{Dialect, OptionOverrides};
use brink_runtime::{DotNetRng, Step, Story};

pub(super) fn play(name: &str, source: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);

    let options = OptionOverrides {
        dialect: Some(Dialect::Brink),
        ..OptionOverrides::default()
    };
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("brink-visits-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create a folder");
    let entry = dir.join(name);
    std::fs::write(&entry, source).expect("write the story");
    let output = brink_compiler::compile_path_with_options(&entry, options);
    std::fs::remove_dir_all(&dir).ok();
    assert!(output.is_ok(), "{:?}\n{source}", output.as_ref().err());
    let data = output.expect("just asserted above").data;
    let (program, line_tables) = brink_runtime::link(&data).expect("link");
    let mut story: Story<DotNetRng> = Story::new(Arc::new(program), line_tables);
    let mut text = String::new();
    for _ in 0..100 {
        match story.continue_single().expect("runtime") {
            Step::Line(line) => text += &line.text,
            Step::Choices(_) => story.choose(0).expect("has a choice"),
            _ => break,
        }
    }
    text
}

#[test]
fn a_count_is_kept_wherever_a_brink_story_asks_for_it() {
    for body in [
        "~ let p = P { a: shop }\n  Got {p.a}.",
        "~ let p = P { a: 0 }\n  ~ p.a = shop\n  Got {p.a}.",
        "~ let h = same\n  Got {h(shop)}.",
        "~ let n = 0\n  ~ {\n    while n < shop { n += 1; }\n  }\n  Got {n}.",
        "Got {string(shop)}.",
        "Got {int(shop)}.",
    ] {
        let source = format!(
            "struct P {{ a: int }}\n\
             fn same(a: int): int {{ return a; }}\n\
             flow main() {{\n  -> shop ->\n  -> shop ->\n  {body}\n  -> DONE\n}}\n\
             flow shop() {{\n  Shop.\n  return;\n}}\n"
        );
        assert_eq!(
            play("story.brink", &source),
            "Shop.\nShop.\nGot 2.\n",
            "{body}"
        );
    }
}

#[test]
fn a_target_in_an_array_is_counted() {
    for (declaration, temp) in [
        ("VAR xs = #[-> shop]", "~ temp t = xs[0]"),
        (
            "VAR xs = #[#[-> shop]]",
            "~ temp ys = xs[0]\n~ temp t = ys[0]",
        ),
        ("VAR xs = #{1: -> shop}", "~ temp t = xs[1]"),
        ("", "~ temp xs = #[-> shop]\n~ temp t = xs[0]"),
    ] {
        let source = format!(
            "{declaration}\n-> town ->\n-> town ->\n{temp}\n\
             Got {{READ_COUNT(t)}} {{TURNS_SINCE(t)}}.\n-> END\n\
             == town\n-> shop ->\n->->\n== shop\nShop.\n->->\n"
        );
        assert_eq!(
            play("story.ink", &source),
            "Shop.\nShop.\nGot 2 0.\n",
            "{temp}"
        );
    }
}
