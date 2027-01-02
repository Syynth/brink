//! A temp keeps its value while the story is in another knot (#3905).
//!
//! `.ink` is checked against ink in `tests/tier4-generated/`. This file has
//! what ink can't settle: `.brink`, where two flows never share a local, and
//! the debugger.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use brink_compiler::OptionOverrides;
use brink_format::Value;
use brink_runtime::{DebugValue, DotNetRng, Step, Story, link};

/// The story whose entry is the first of `files`.
#[expect(clippy::expect_used, reason = "test helper")]
fn story(files: &[(&str, &str)]) -> Story<DotNetRng> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("brink-3905-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create the fixture directory");
    for (name, text) in files {
        std::fs::write(dir.join(name), text).expect("write a fixture file");
    }
    // A `.brink` story needs one to have more than one file.
    std::fs::write(dir.join("brink.toml"), "").expect("write brink.toml");
    let options = OptionOverrides {
        debug_info: true,
        ..OptionOverrides::default()
    };
    let compiled = brink_compiler::compile_path_with_options(&dir.join(files[0].0), options);
    std::fs::remove_dir_all(&dir).expect("remove the fixture directory");
    let (program, lines) = link(&compiled.expect("compiles").data).expect("links");
    Story::new(Arc::new(program), lines)
}

#[expect(clippy::expect_used, reason = "test helper")]
fn play(story: &mut Story<DotNetRng>) -> String {
    let steps = story.continue_maximally().expect("the story runs");
    let text: Vec<String> = steps
        .into_iter()
        .filter_map(|step| match step {
            Step::Line(line) => Some(line.text),
            _ => None,
        })
        .collect();
    text.concat()
}

/// Each `gold` has its own type, so sharing it by name as ink does would put
/// text in an `int`.
#[test]
fn two_flows_of_a_brink_story_never_share_a_local() {
    let mut story = story(&[(
        "main.brink",
        r#"flow main() {
  -> shop(10)
}
flow shop(gold: int) {
  ~ let item = "sword"
  (top) Gold {gold}, {item}.
  {?
    * [Buy] -> buy(3)
    * [Ask] -> ask("how much")
    + [Leave] -> END
  }
}
flow buy(price: int) {
  ~ let gold = "text"
  Costs {price} {gold}.
  -> shop.top
}
flow ask(what: string) {
  ~ let item = 7
  Asked {what} {item}.
  -> buy(item)
}
"#,
    )]);
    assert_eq!(play(&mut story), "Gold 10, sword.\n");
    story.choose(0).expect("Buy");
    assert_eq!(play(&mut story), "Costs 3 text.\nGold 10, sword.\n");
    story.choose(0).expect("Ask");
    assert_eq!(
        play(&mut story),
        "Asked how much 7.\nCosts 7 text.\nGold 10, sword.\n"
    );
}

/// A nested flow uses the slots of the flow around it. Two modules can have a
/// flow of the same name, and each must find its own.
#[test]
fn nested_flows_find_the_locals_of_their_own_flow() {
    let main = r#"import story::shop

flow main() {
  -> room(5)
  flow back() {
    -> shop::room(7)
  }
}
flow room(size: int) {
  ~ let word = "main"
  Room {size} {word}.
  -> inner(2)
  flow inner(k: int) {
    Inner {k} {size}.
    -> main.back
  }
}
"#;
    let shop = r#"pub flow room(name: int) {
  ~ let size = "shop"
  Shop {name} {size}.
  -> inner(3)
  flow inner(z: int) {
    Shop inner {z} {name}.
    -> other("x", z)
  }
  flow again() {
    Again {name}.
    -> END
  }
}
flow other(t: string, n: int) {
  ~ let size = 4
  Other {t} {n} {size}.
  -> room.again
}
"#;
    let mut story = story(&[("main.brink", main), ("shop.brink", shop)]);
    assert_eq!(
        play(&mut story),
        "Room 5 main.\nInner 2 5.\nShop 7 shop.\nShop inner 3 7.\nOther x 3 4.\nAgain 7.\n"
    );
}

/// The debugger shows and edits the temps of the knot the story is in.
#[test]
fn the_debugger_sees_the_right_temps_after_a_divert() {
    let mut story = story(&[(
        "main.ink",
        "\
-> shop(10)
== shop(gold)
~ temp item = 1
-> buy(3)
- (paid) Paid {gold}.
-> END
== buy(price)
~ temp tax = 2
* [Pay {price}]
  {price} {tax}
  -> shop.paid
",
    )]);
    play(&mut story);

    let locals = |story: &Story<DotNetRng>| -> Vec<(u16, String, DebugValue)> {
        story.debug_snapshot().call_stack[0]
            .locals
            .iter()
            .flatten()
            .map(|local| (local.slot, local.name.clone(), local.value.clone()))
            .collect()
    };
    let seen = locals(&story);
    let names: Vec<&str> = seen.iter().map(|(_, name, _)| name.as_str()).collect();
    assert_eq!(names, ["price", "tax"]);
    assert!(matches!(seen[0].2, DebugValue::Int(3)), "{seen:?}");
    assert!(matches!(seen[1].2, DebugValue::Int(2)), "{seen:?}");

    let (price, tax) = (seen[0].0, seen[1].0);
    assert_eq!(story.debug_temp(0, price), Some(&Value::Int(3)));
    assert!(story.debug_set_temp(0, price, Value::Int(30)));
    assert!(story.debug_set_temp(0, tax, Value::Int(20)));
    assert!(matches!(locals(&story)[0].2, DebugValue::Int(30)));
}
