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
                   struct Box {\n  size: int\n}\n\
                   pub fn show(): string { return \"{h}{LIST_ALL(h)}\"; }\n\
                   pub fn second(): List<Mood> { return Mood(2); }\n\
                   pub fn rank(m: List<Mood>): int { return LIST_VALUE(m); }\n";

const OWN: &str = "flags Mood = sad, calm\n\
                   var g = Mood.sad\n\
                   fn count(m: List<Mood>): int { return LIST_COUNT(m); }\n";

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

#[test]
fn another_file_does_not_make_an_item_ambiguous() {
    plays(
        &main_with("", OWN, "  A {calm} {sad} {g}"),
        "A calm sad sad",
    );
    plays(
        &main_with("{h, show}", OWN, "  A {LIST_ALL(calm)} {show()}"),
        "A sad, calm wildwild, calm, odd",
    );
    // Its own `calm` wins over an imported one.
    plays(
        &main_with(
            "{Mood, n}",
            "flags Sea = calm, high\n",
            "  A {LIST_ALL(calm)} {n}",
        ),
        "A calm, high calm",
    );
    // Two of its own don't have an order.
    fails(
        &main_with("", "flags Sea = calm\nflags Sky = calm\n", "  A {calm}"),
        &[
            "E027 ambiguous bare list item reference: `calm` — qualify with the list name (e.g., \
             `ListName.calm`)",
        ],
    );
}

/// Two imported lists with a `calm` don't have an order either.
#[test]
fn two_imported_items_are_ambiguous() {
    let main = "use story::inn::{Mood};\nuse story::sea::{Sea};\n\
                flow main() {\n  A {ITEM}\n  -> END\n}\n";
    let played = |item: &str| {
        play(&[
            ("main.brink", &main.replace("ITEM", item)),
            ("inn.brink", INN),
            ("sea.brink", "pub flags Sea = calm, high\n"),
        ])
    };
    assert_eq!(
        played("calm").errors,
        [
            "E027 ambiguous bare list item reference: `calm` — qualify with the list name (e.g., \
             `ListName.calm`)"
        ]
    );
    assert_eq!(played("Sea.calm").text.trim_end(), "A calm");
    assert_eq!(played("high").text.trim_end(), "A high");
}

/// Of two files with a `Mood`, the imported one is meant.
#[test]
fn the_imported_flags_are_the_ones_of_their_file() {
    for (inn, zoo) in [("inn", "zoo"), ("zoo", "inn")] {
        let main = format!(
            "use story::{inn}::{{Mood}};\nfn all(m: List<Mood>): string {{ \
             return \"{{LIST_ALL(m)}}\"; }}\nvar v = calm\n\
             flow main() {{\n  A {{all(Mood.calm)}} {{all(v)}}\n  -> END\n}}\n"
        );
        let played = play(&[
            ("main.brink", &main),
            (&format!("{inn}.brink"), INN),
            (&format!("{zoo}.brink"), "pub flags Mood = calm, far\n"),
        ]);
        assert_eq!(played.errors, Vec::<String>::new(), "{main}");
        assert_eq!(
            played.text.trim_end(),
            "A wild, calm, odd wild, calm, odd",
            "{main}"
        );
    }
}

/// Importing the whole module doesn't make its short names work.
#[test]
fn a_module_import_does_not_bring_in_bare_items() {
    for other in ["inn", "zoo"] {
        let played = play_next_to(&main_with("", "", "  A {wild}"), other);
        let error = &played.errors[0];
        assert!(error.starts_with("E025 unresolved cross-module"), "{error}");
        let main = format!("use story::{other};\n{}", main_with("", "", "  A {odd}"));
        let played = play_next_to(&main, other);
        assert_eq!(played.errors.len(), 1, "{:?}", played.errors);
        assert!(played.errors[0].starts_with("E025"), "{:?}", played.errors);
    }
}

#[test]
fn a_name_that_the_file_can_see_comes_first() {
    // The other file has a private `const double` and a private `var len`.
    let own = "fn double(x: int): int { return x * 2; }\nvar alias = double\n\
               fn twice(f: fn(int): int, x: int): int { return f(f(x)); }\n";
    plays(
        &main_with(
            "{show}",
            own,
            "  A {double(2)} {alias(3)} {twice(double, 1)}",
        ),
        "A 4 6 4",
    );
    plays(
        &main_with("{show}", "", "  A {len([1, 2])} {len([1])}"),
        "A 2 1",
    );
    plays(
        &main_with(
            "{show}",
            "flow double() {\n  D\n  -> END\n}\n",
            "  A\n  -> double",
        ),
        "A\nD",
    );
    // `Mood` brings in its item `odd`.
    let own = "fn odd(x: int): int { return x + 1; }\nvar alias = odd\n";
    plays(
        &main_with("{Mood, show}", own, "  A {alias(3)} {odd(4)} {Mood.odd}"),
        "A 4 5 odd",
    );
}

#[test]
fn the_flags_of_another_file_are_a_type_of_their_own() {
    fails(
        &main_with("{h, show}", OWN, "  A {count(h)} {show()}"),
        &[
            "E063 argument 1 of call to `count` has type `List<story::OTHER::Mood>` but its known \
             type expects `List<story::main::Mood>`",
        ],
    );
    fails(
        &main_with("{h, show}", OWN, "  ~ g = h\n  A {show()}"),
        &[
            "E063 `g` has type `List<story::OTHER::Mood>` but its declared type is \
             `List<story::main::Mood>`",
        ],
    );
    plays(
        &main_with(
            "{h, rank}",
            OWN,
            "  ~ g = calm\n  A {count(g)} {rank(h)} {g}",
        ),
        "A 1 1 calm",
    );
}

#[test]
fn a_written_list_type_has_to_be_visible() {
    let takes = |list: &str| format!("fn one(m: List<{list}>): int {{ return 1; }}\n");
    fails(
        &main_with("{show}", &takes("Tide"), "  A"),
        &["E087 reference to a `#@private` definition in another module: `Tide`"],
    );
    fails(
        &main_with("{show}", &takes("Mood"), "  A"),
        &[
            "E025 unresolved cross-module reference `Mood` — import it from `story::OTHER` (see modules-spec §2)",
        ],
    );
    // A struct in another file has the name of this file's list.
    let own = format!("flags Box = open, shut\n{}", takes("Box"));
    plays(&main_with("{show}", &own, "  A {one(open)}"), "A 1");
}

#[test]
fn flags_can_be_imported_under_another_name() {
    let own = format!(
        "{OWN}var o: List<Other> = Other.odd\nvar p = Other.wild\n\
         fn all(m: List<Other>): string {{ return \"{{LIST_ALL(m)}}\"; }}\n"
    );
    plays(
        &main_with(
            "{Mood as Other, h, rank}",
            &own,
            "  ~ h = Other.calm\n  A {Other.calm} {o} {p} {all(h)} {rank(Other.odd)} {g}",
        ),
        "A calm odd wild wild, calm, odd 3 sad",
    );
    fails(
        &main_with("{Mood as Other, rank}", &own, "  A {rank(g)}"),
        &[
            "E063 argument 1 of call to `rank` has type `List<story::main::Mood>` but its known \
             type expects `List<story::OTHER::Mood>`",
        ],
    );
    fails(
        &main_with("{Mood as Other}", "", "  A {Other.none}"),
        &["E025 unresolved variable reference: `Other.none`"],
    );
}

/// `Mood(1)` is the first item of `Mood`.
#[test]
fn a_number_is_looked_up_in_the_right_flags() {
    let own = format!("use story::OTHER::{{Mood as Other}};\n{OWN}");
    plays(
        &main_with("{second}", &own, "  A {Mood(1)} {second()} {Other(3)}"),
        "A sad calm odd",
    );
    plays(
        &main_with("{second}", "flags Mood = sad\n", "  A {second()}"),
        "A calm",
    );
}

/// An empty list still knows which list it came from.
#[test]
fn an_empty_list_remembers_the_right_flags() {
    let own = format!("{OWN}var a = Flags {{ calm }}\nvar b = calm\nvar c = Mood.calm\n");
    let body = "  ~ a -= calm\n  ~ b -= calm\n  ~ c -= calm\n  ~ let d = Flags { calm }\n  ~ d -= calm\n  \
                ~ let e = calm\n  ~ e -= calm\n  \
                A {LIST_ALL(a)}; {LIST_ALL(b)}; {LIST_ALL(c)}; {LIST_ALL(d)}; {LIST_ALL(e)}";
    plays(
        &main_with("{show}", &own, body),
        "A sad, calm; sad, calm; sad, calm; sad, calm; sad, calm",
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

/// Two other files declare the same names, and one is imported under others.
#[test]
fn a_name_means_the_one_that_is_imported_as_it() {
    let inn = "pub flags Mood = wild, calm\n\
               pub struct Guest {\n  n: int\n}\n\
               pub fn who(): string { return \"inn\"; }\n\
               pub fn rank(m: List<Mood>): int { return LIST_VALUE(m); }\n";
    let zoo = "pub flags Mood = sad, calm, odd\n\
               pub struct Guest {\n  s: string\n}\n\
               pub fn who(): string { return \"zoo\"; }\n";
    for [a, b] in [["inn", "zoo"], ["zoo", "inn"]] {
        let uses = format!(
            "use story::{a}::{{Mood, Guest, who, rank}};\n\
             use story::{b}::{{Mood as Other, Guest as Animal, who as what}};\n"
        );
        let played = |body: &str| {
            let main = format!(
                "{uses}var x = Guest {{ n: 2 }}\nvar y: Animal = Animal {{ s: \"cat\" }}\n\
                 var m: List<Mood> = Mood.calm\nvar o: List<Other> = Other.calm\n\
                 flow main() {{\n  {body}\n  -> END\n}}\n"
            );
            let sources = [
                ("main.brink", &*main),
                (&*format!("{a}.brink"), inn),
                (&*format!("{b}.brink"), zoo),
            ];
            play(&sources)
        };
        let all = played(
            "A {who()} {what()} {x.n} {y.s} {LIST_ALL(m)}; {LIST_ALL(o)}; {rank(m)} {Mood.wild} \
             {Other.odd} {odd}",
        );
        assert_eq!(all.errors, Vec::<String>::new(), "{uses}");
        let text = "A inn zoo 2 cat wild, calm; sad, calm, odd; 2 wild odd odd";
        assert_eq!(all.text.trim_end(), text, "{uses}");
        // Both lists are imported, and both have a `calm`.
        assert_eq!(
            played("A {calm}").errors,
            [
                "E027 ambiguous bare list item reference: `calm` — qualify with the list name \
                 (e.g., `ListName.calm`)"
            ]
        );
    }
}
