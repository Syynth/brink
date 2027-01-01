//! `flags` and their items, used from another `.brink` file (issues #3915,
//! #3917), and names that a file can see next to ones that it can't (#1967).
//!
//! Every project here is checked twice, with the second file sorted before and
//! after `main.brink`: which of two names was picked used to depend on that.

use crate::brink_project::{Played, play, play_ink};

/// What `inn.brink` has. `Mood` and `calm` are in `main.brink`'s `OWN` too.
const INN: &str = "pub flags Mood = wild, calm, odd\n\
                   flags Tide = low, hidden\n\
                   pub var h = Mood.wild\n\
                   pub var n = calm\n\
                   const double = 5\n\
                   var len = 3\n\
                   pub fn show(): string { return \"{h}{LIST_ALL(h)}\"; }\n\
                   pub fn rank(m: List<Mood>): int { return LIST_VALUE(m); }\n";

/// `main.brink`: a `use` line for `names`, `declarations`, and `flow main`.
fn main_with(names: &str, declarations: &str, body: &str) -> String {
    let uses = if names.is_empty() {
        String::new()
    } else {
        format!("use story::OTHER::{names};\n")
    };
    format!("{uses}{declarations}flow main() {{\n{body}\n  -> END\n}}\n")
}

/// `main.brink` next to a second file called `other`, which `OTHER` stands for.
fn play_next_to(main: &str, other: &str) -> Played {
    let main = main.replace("OTHER", other);
    play(&[("main.brink", &main), (&format!("{other}.brink"), INN)])
}

/// Plays `main`, and it prints `text`, wherever the second file sorts.
fn plays(main: &str, text: &str) {
    for other in ["inn", "zoo"] {
        let played = play_next_to(main, other);
        assert_eq!(played.errors, Vec::<String>::new(), "{other}: {main}");
        assert_eq!(played.text.trim_end(), text, "{other}: {main}");
    }
}

/// `main` has exactly these errors.
fn fails(main: &str, expected: &[&str]) {
    for other in ["inn", "zoo"] {
        let played = play_next_to(main, other);
        let expected: Vec<_> = expected.iter().map(|e| e.replace("OTHER", other)).collect();
        assert_eq!(played.errors, expected, "{other}: {main}");
    }
}

#[test]
fn the_items_of_imported_flags_can_be_used() {
    plays(
        &main_with("{Mood}", "", "  A {Mood.odd} {odd} {LIST_ALL(calm)}"),
        "A odd odd wild, calm, odd",
    );
    plays(
        &main_with(
            "{Mood, h, rank, show}",
            "var m: List<Mood> = Mood.calm\nconst c = odd\n\
             fn same(x: List<Mood>): bool { return x == wild; }\n",
            "  ~ m += odd\n  ~ h = odd\n  A {m} {rank(c)} {same(Mood.wild)} {rank(calm)} {show()}",
        ),
        "A calm, odd 3 true 2 oddwild, calm, odd",
    );
}

#[test]
fn a_private_item_stays_private() {
    fails(
        &main_with("{show}", "", "  A {Tide.low} {hidden}"),
        &[
            "E087 reference to a `#@private` definition in another module: `Tide.hidden`",
            "E087 reference to a `#@private` definition in another module: `Tide.low`",
        ],
    );
}

#[test]
fn public_flags_that_are_not_imported_have_to_be() {
    let error = |item: &str| {
        format!(
            "E025 unresolved cross-module reference `{item}` — import it from `story::OTHER` (see \
             modules-spec §2)"
        )
    };
    fails(
        &main_with("{show}", "", "  A {Mood.odd} {wild}"),
        &[&error("Mood.odd"), &error("Mood.wild")],
    );
}

/// `LIST` in `.ink` with modules works the same way.
#[test]
fn the_items_of_an_imported_ink_list_can_be_used() {
    let inn = "#@module(inn)\n#@public\nLIST Mood = wild, calm\nLIST Tide = low\n\
               === square\n-> DONE\n";
    let main = |names: &str, body: &str| {
        format!("#@module(main)\nINCLUDE inn.ink\nIMPORT {{ {names} }} FROM inn\n{body}\n-> END\n")
    };
    let played = |main: &str| play_ink(&[("main.ink", main), ("inn.ink", inn)]);
    let played_mood = played(&main("Mood", "{Mood.wild} {calm} {LIST_ALL(wild)}"));
    assert_eq!(played_mood.errors, Vec::<String>::new());
    assert_eq!(played_mood.text.trim_end(), "wild calm wild, calm");
    assert_eq!(
        played(&main("Mood", "{Tide.low}")).errors,
        ["E087 reference to a `#@private` definition in another module: `Tide.low`"]
    );
}
