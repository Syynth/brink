use rowan::{TextRange, TextSize};
use tower_lsp::lsp_types;

pub use brink_ide::LineIndex;

pub fn to_lsp_range(range: TextRange, idx: &LineIndex) -> lsp_types::Range {
    let (start_line, start_col) = idx.line_col(range.start());
    let (end_line, end_col) = idx.line_col(range.end());
    lsp_types::Range {
        start: lsp_types::Position::new(start_line, start_col),
        end: lsp_types::Position::new(end_line, end_col),
    }
}

pub fn to_text_size(pos: lsp_types::Position, idx: &LineIndex) -> TextSize {
    idx.offset(pos.line, pos.character)
}

pub fn symbol_kind_to_lsp(kind: brink_ir::SymbolKind) -> lsp_types::SymbolKind {
    match kind {
        brink_ir::SymbolKind::Knot | brink_ir::SymbolKind::External => {
            lsp_types::SymbolKind::FUNCTION
        }
        brink_ir::SymbolKind::Stitch => lsp_types::SymbolKind::METHOD,
        brink_ir::SymbolKind::Variable
        | brink_ir::SymbolKind::Param
        | brink_ir::SymbolKind::Temp => lsp_types::SymbolKind::VARIABLE,
        brink_ir::SymbolKind::Constant => lsp_types::SymbolKind::CONSTANT,
        brink_ir::SymbolKind::List => lsp_types::SymbolKind::ENUM,
        brink_ir::SymbolKind::ListItem => lsp_types::SymbolKind::ENUM_MEMBER,
        brink_ir::SymbolKind::Label => lsp_types::SymbolKind::KEY,
        brink_ir::SymbolKind::Struct => lsp_types::SymbolKind::STRUCT,
    }
}

/// `brink_ir::Severity::Info`/`Hint` map to LSP's `INFORMATION`/`HINT`
/// respectively (issue #1162) — the LSP spec keeps these as two distinct
/// severities (`textDocument/publishDiagnostics`'s `DiagnosticSeverity`), so
/// this maps both explicitly rather than collapsing them onto one.
pub fn severity_to_lsp(sev: brink_ir::Severity) -> lsp_types::DiagnosticSeverity {
    match sev {
        brink_ir::Severity::Error => lsp_types::DiagnosticSeverity::ERROR,
        brink_ir::Severity::Warning => lsp_types::DiagnosticSeverity::WARNING,
        brink_ir::Severity::Info => lsp_types::DiagnosticSeverity::INFORMATION,
        brink_ir::Severity::Hint => lsp_types::DiagnosticSeverity::HINT,
    }
}

/// Diagnostic codes whose flagged source range is literally unnecessary —
/// safe to delete without changing behavior — get LSP's
/// `DiagnosticTag::UNNECESSARY` (issue #1618, the tagging half of #1162 that
/// PR #1615 deferred). Clients such as VS Code render `Unnecessary`-tagged
/// diagnostics as dimmed/faded text instead of an underline, which is the
/// actual UX #1162 asked for on top of the `Info`/`Hint` severity tier.
///
/// Deliberately narrow. Included:
/// - [`E033`](brink_ir::DiagnosticCode::E033) — unreachable code after a
///   divert: the flagged statements can never execute.
/// - [`E095`](brink_ir::DiagnosticCode::E095) — `#@was(name)` naming the
///   definition's own current name: a no-op alias entry.
///
/// Deliberately excluded, despite sounding similar:
/// - `E014` ("logic line has no effect") also fires on a malformed
///   temp-decl/assignment with a missing identifier or value — that needs
///   fixing, not deleting, so dimming it would misdirect the author.
/// - [`E092`](brink_ir::DiagnosticCode::E092) — a `#@public`/`#@private`
///   override that restates the module's own default. The *directive* is
///   what's removable, but `E092`'s emission site
///   (`brink-analyzer::manifest::insert_symbol`) reports on `sym.range`,
///   which is `DeclaredSymbol::range` — the declaration's *name* span
///   (`Knot::name.range`/`Stitch::name.range` at HIR-lowering time), not the
///   directive's own range. HIR does carry a directive-level range
///   (`VisibilityDirective::range`), but it never reaches `DeclaredSymbol`:
///   `Knot::visibility`/`DeclaredSymbol::visibility` keep only
///   `Option<VisibilityMark>`, unlike `was: Option<(String, TextRange)>`,
///   which is exactly why `E095` above *can* be included. Tagging `E092`
///   today would dim the knot/stitch/VAR *name* — telling a client "this
///   definition is dead, delete it", which is false. Re-include once
///   `VisibilityDirective::range` is plumbed through to
///   `DeclaredSymbol::visibility` so `E092` can anchor on the directive
///   (tracked as a follow-up).
/// - `E131` (`<-` splice used outside a choice point) is documented as
///   ambiguous with literal dialogue punctuation the author may have meant
///   to keep — tagging it Unnecessary would tell a client to fade text that
///   might not be dead at all.
/// - `E151` (asymmetric choice-branch dead end, issue #1219) flags a branch
///   that is *missing* a divert; the flagged text itself is exactly what the
///   author needs to keep and extend, not delete.
///
/// This is independent of #1617 (whether any code's *default* severity
/// should move into the `Info`/`Hint` tier, still an open decision): the
/// tag is orthogonal to severity and applies to a code's diagnostics at
/// whatever severity they end up published at, including the `Warning`
/// default these codes carry today.
fn is_unnecessary(code: brink_ir::DiagnosticCode) -> bool {
    matches!(
        code,
        brink_ir::DiagnosticCode::E033 | brink_ir::DiagnosticCode::E095
    )
}

/// `tags` carries `DiagnosticTag::UNNECESSARY` for the narrow set of codes
/// [`is_unnecessary`] recognizes (issue #1618).
pub fn problem_to_lsp(problem: &brink_db::Problem, idx: &LineIndex) -> lsp_types::Diagnostic {
    let diagnostic = &problem.diagnostic;
    let code = diagnostic.code;
    lsp_types::Diagnostic {
        range: to_lsp_range(diagnostic.range, idx),
        severity: Some(severity_to_lsp(problem.severity)),
        code: Some(lsp_types::NumberOrString::String(code.as_str().to_owned())),
        source: Some("brink".to_owned()),
        message: diagnostic.message.clone(),
        tags: is_unnecessary(code).then(|| vec![lsp_types::DiagnosticTag::UNNECESSARY]),
        ..Default::default()
    }
}

/// A problem with a `brink.toml`, at its start.
pub fn config_problem_to_lsp(
    message: String,
    severity: brink_ir::Severity,
) -> lsp_types::Diagnostic {
    lsp_types::Diagnostic {
        severity: Some(severity_to_lsp(severity)),
        source: Some("brink.toml".to_owned()),
        message,
        ..Default::default()
    }
}

/// Why a `brink.toml` can't be read, at the place in `text` that it's about.
pub fn config_error_to_lsp(
    error: &brink_project_config::ConfigError,
    text: Option<&str>,
) -> lsp_types::Diagnostic {
    let mut problem = config_problem_to_lsp(error.to_string(), brink_ir::Severity::Error);
    if let (Some(span), Some(text)) = (error.span(), text)
        && let (Ok(start), Ok(end)) = (u32::try_from(span.start), u32::try_from(span.end))
    {
        let range = TextRange::new(start.into(), end.into());
        problem.range = to_lsp_range(range, &LineIndex::new(text));
    }
    problem
}

/// Why the host manifest that a `brink.toml` names can't be used, on the line
/// that names it. It's a warning, because the editor carries on without one.
pub fn manifest_error_to_lsp(
    error: &brink_environment::HostManifestError,
    text: &str,
) -> lsp_types::Diagnostic {
    let mut problem = config_problem_to_lsp(error.to_string(), brink_ir::Severity::Warning);
    let names_it = |line: &str| {
        let value = line.trim_start().strip_prefix("manifest");
        value.is_some_and(|value| value.trim_start().starts_with('='))
    };
    let line = text.lines().position(names_it);
    if let Some(line) = line.and_then(|line| u32::try_from(line).ok()) {
        problem.range = lsp_types::Range {
            start: lsp_types::Position::new(line, 0),
            end: lsp_types::Position::new(line + 1, 0),
        };
    }
    problem
}

/// Undeclared-rename detection (issue #1672 part 2, docs/modules-spec.md
/// §5): render a [`brink_ide::rename_detection::RenameSuspicion`] as a
/// `DiagnosticSeverity::HINT` — advisory, never blocking, distinct from the
/// compiler's own `E`-coded diagnostics (this isn't one; it's authoring-time
/// guidance, not something a compile can fail on). `code` is a stable
/// string tag (not a [`brink_ir::DiagnosticCode`] — the registry is for
/// compiler-produced diagnostics; this one is computed by diffing two
/// `SymbolManifest`s across an edit, which the compiler pipeline never
/// sees) so client-side tooling can filter on it if it wants to.
pub fn rename_suspicion_to_lsp(
    suspicion: &brink_ide::rename_detection::RenameSuspicion,
    native: bool,
    idx: &LineIndex,
) -> lsp_types::Diagnostic {
    let record = if native {
        format!("`@[was({})]` above it", suspicion.old_name)
    } else {
        format!("`#@was({})` here", suspicion.old_name)
    };
    lsp_types::Diagnostic {
        range: to_lsp_range(suspicion.new_range, idx),
        severity: Some(lsp_types::DiagnosticSeverity::HINT),
        code: Some(lsp_types::NumberOrString::String(
            "rename-suspicion".to_owned(),
        )),
        source: Some("brink".to_owned()),
        message: format!(
            "`{}` disappeared and `{}` appeared — did you rename it? Add {record} to \
             record the migration (docs/modules-spec.md §5) so saves made under the old name \
             still rebind.",
            suspicion.old_name, suspicion.new_name
        ),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_lsp_range_roundtrip() {
        let src = "abc\ndef\nghi";
        let idx = LineIndex::new(src);
        let range = TextRange::new(TextSize::from(4), TextSize::from(7));
        let lsp = to_lsp_range(range, &idx);
        assert_eq!(lsp.start, lsp_types::Position::new(1, 0));
        assert_eq!(lsp.end, lsp_types::Position::new(1, 3));

        let start = to_text_size(lsp.start, &idx);
        let end = to_text_size(lsp.end, &idx);
        assert_eq!(start, TextSize::from(4));
        assert_eq!(end, TextSize::from(7));
    }

    #[test]
    fn symbol_kind_mapping() {
        assert_eq!(
            symbol_kind_to_lsp(brink_ir::SymbolKind::Knot),
            lsp_types::SymbolKind::FUNCTION,
        );
        assert_eq!(
            symbol_kind_to_lsp(brink_ir::SymbolKind::List),
            lsp_types::SymbolKind::ENUM,
        );
        assert_eq!(
            symbol_kind_to_lsp(brink_ir::SymbolKind::Label),
            lsp_types::SymbolKind::KEY,
        );
    }

    #[test]
    fn severity_mapping() {
        assert_eq!(
            severity_to_lsp(brink_ir::Severity::Error),
            lsp_types::DiagnosticSeverity::ERROR,
        );
        assert_eq!(
            severity_to_lsp(brink_ir::Severity::Warning),
            lsp_types::DiagnosticSeverity::WARNING,
        );
    }

    /// #1162: `Info`/`Hint` must map to LSP's `INFORMATION`/`HINT`
    /// respectively, not collapse onto `WARNING` or onto each other.
    #[test]
    fn severity_mapping_info_and_hint_are_distinct() {
        assert_eq!(
            severity_to_lsp(brink_ir::Severity::Info),
            lsp_types::DiagnosticSeverity::INFORMATION,
        );
        assert_eq!(
            severity_to_lsp(brink_ir::Severity::Hint),
            lsp_types::DiagnosticSeverity::HINT,
        );
    }

    fn problem(code: brink_ir::DiagnosticCode, severity: brink_ir::Severity) -> brink_db::Problem {
        brink_db::Problem {
            diagnostic: brink_ir::Diagnostic {
                file: brink_ir::FileId(0),
                range: TextRange::new(TextSize::from(0), TextSize::from(1)),
                message: "test".to_owned(),
                code,
            },
            severity,
        }
    }

    /// Whatever the code's own severity is, the project's settings have decided
    /// (#1163, #1367, #1162).
    #[test]
    fn a_problem_is_as_bad_as_the_project_says() {
        let idx = LineIndex::new("x");
        for (severity, expected) in [
            (
                brink_ir::Severity::Error,
                lsp_types::DiagnosticSeverity::ERROR,
            ),
            (
                brink_ir::Severity::Warning,
                lsp_types::DiagnosticSeverity::WARNING,
            ),
            (
                brink_ir::Severity::Info,
                lsp_types::DiagnosticSeverity::INFORMATION,
            ),
            (
                brink_ir::Severity::Hint,
                lsp_types::DiagnosticSeverity::HINT,
            ),
        ] {
            let problem = problem(brink_ir::DiagnosticCode::E014, severity);
            assert_eq!(problem_to_lsp(&problem, &idx).severity, Some(expected));
        }
    }

    /// Clients fade text that is tagged unnecessary, so only text that can be
    /// deleted is (#1618). [`is_unnecessary`] says why the others aren't.
    #[test]
    fn only_text_that_can_be_deleted_is_tagged_unnecessary() {
        use brink_ir::DiagnosticCode as Code;

        let idx = LineIndex::new("x");
        let tags = |code| problem_to_lsp(&problem(code, brink_ir::Severity::Warning), &idx).tags;
        for code in [Code::E033, Code::E095] {
            let unnecessary = Some(vec![lsp_types::DiagnosticTag::UNNECESSARY]);
            assert_eq!(tags(code), unnecessary, "{code:?}");
        }
        for code in [Code::E092, Code::E014, Code::E131] {
            assert_eq!(tags(code), None, "{code:?}");
        }
    }
}
