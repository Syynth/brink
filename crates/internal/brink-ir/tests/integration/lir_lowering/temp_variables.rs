use crate::lir_lowering::support::*;
use brink_ir::lir;

// ─── Temp variables ─────────────────────────────────────────────────

#[test]
fn temp_decl_in_knot() {
    let p = lower_ink(
        "\
== func ==
~ temp x = 42
-> END
",
    );
    let knot = find_child(&p.root, "func");
    let has_temp = knot.body.iter().any(|s| {
        matches!(
            &s.kind,
            lir::StmtKind::DeclareTemp {
                slot: 0,
                value: Some(lir::Expr {
                    kind: lir::ExprKind::Int(42),
                    ..
                }),
                ..
            }
        )
    });
    assert!(has_temp, "knot should have temp declaration at slot 0");
}

#[test]
fn params_occupy_first_temp_slots() {
    let p = lower_ink(
        "\
== func(a, b) ==
~ temp c = 0
-> END
",
    );
    let knot = find_child(&p.root, "func");
    assert_eq!(knot.params.len(), 2);
    assert_eq!(knot.params[0].slot, 0);
    assert_eq!(knot.params[1].slot, 1);
    assert_eq!(knot.temps.len(), 3);

    let has_temp_at_2 = knot
        .body
        .iter()
        .any(|s| matches!(&s.kind, lir::StmtKind::DeclareTemp { slot: 2, .. }));
    assert!(has_temp_at_2, "temp 'c' should be at slot 2 (after params)");
}

/// A knot lists its temps' names, so that the runtime can find them again after
/// a divert to another knot (#3905). Its stitches' parameters use the same
/// slots. A function's frame ends with the call, so it lists none.
#[test]
fn a_knot_lists_the_names_of_its_temps() {
    let p = lower_ink(
        "\
== shop(gold) ==
~ temp tax = 1
-> END
= counter(item)
-> END
== function f(x) ==
~ temp y = x
~ return y
",
    );
    let names = |knot: &str| -> Vec<Option<&str>> {
        find_child(&p.root, knot)
            .temps
            .iter()
            .map(|name| name.map(|id| p.name_table[usize::from(id.0)].as_str()))
            .collect()
    };
    assert_eq!(names("shop"), [Some("gold"), Some("item"), Some("tax")]);
    assert_eq!(names("f"), [None, None]);
}
