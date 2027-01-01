use crate::lir_lowering::support::*;
use brink_ir::lir;
use brink_ir::{FileId, HirFile};

// ─── Return statement ───────────────────────────────────────────────

#[test]
fn return_from_function() {
    let p = lower_ink(
        "\
== function double(x) ==
~ return x * 2
",
    );
    let knot = find_child(&p.root, "double");
    let has_return = knot
        .body
        .iter()
        .any(|s| matches!(&s.kind, lir::StmtKind::Return { value: Some(_), .. }));
    assert!(has_return, "function should have a Return statement");
}

/// B0.2 (contract D5 / F-I#6): tunnel-vs-explicit classification reads the
/// explicit `ReturnKind`, never `ptr` presence. Ink's `->->` has a `ptr`, and must
/// still emit no `E032` and lower to LIR `is_tunnel: true`.
#[test]
fn provenance_carrying_tunnel_return_still_lowers_as_tunnel() {
    let source = "\
== main ==
-> tun ->
-> END

== tun ==
Hello.
->->
";
    let parsed = brink_syntax::parse(source);
    let tree = parsed.tree();
    let file_id = FileId(0);
    let (mut hir, manifest, _diags) = brink_frontend_ink::lower(file_id, &tree);

    let tun = hir
        .knots
        .iter()
        .find(|k| k.name.text == "tun")
        .expect("knot `tun` exists");
    let returns: Vec<_> = tun
        .body
        .stmts
        .iter()
        .filter_map(|stmt| match stmt {
            brink_ir::Stmt::Return(ret) => Some((ret.kind, ret.ptr.is_some())),
            _ => None,
        })
        .collect();
    assert_eq!(returns, [(brink_ir::ReturnKind::TunnelRedirect, true)]);

    brink_ir::hir::normalize_file(&mut hir);

    let files_for_analysis: Vec<(FileId, &HirFile, &brink_ir::SymbolManifest)> =
        vec![(file_id, &hir, &manifest)];
    let result = brink_analyzer::analyze(&files_for_analysis);
    assert!(
        !result
            .diagnostics
            .iter()
            .any(|d| d.code == brink_ir::DiagnosticCode::E032),
        "a provenance-carrying tunnel return must not trip E032: {:?}",
        result.diagnostics
    );

    let files_for_lir: Vec<(FileId, &HirFile)> = vec![(file_id, &hir)];
    let (program, _warnings) = lir::lower_to_program(
        &files_for_lir,
        &result.index,
        &result.resolutions,
        &std::collections::HashMap::new(),
    );
    let program = program.unwrap();
    let tun = find_by_path(&program, "tun");
    let has_tunnel_return = tun.body.iter().any(|s| {
        matches!(
            &s.kind,
            lir::StmtKind::Return {
                is_tunnel: true,
                ..
            }
        )
    });
    assert!(
        has_tunnel_return,
        "provenance-carrying tunnel return must still classify as is_tunnel"
    );
}
