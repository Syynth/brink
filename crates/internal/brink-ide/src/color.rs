//! Color hints — a studio-builtin picker for `color`-widget arguments.
//!
//! When an `EXTERNAL` call argument's semantic type declares the built-in
//! `color` widget (manifest `widget: { kind: "color" }`) and the literal is a
//! quoted hex string, we surface its span + value so the editor can render a
//! color swatch/picker over it. Reuses the same call-site → semantic-type join
//! point as inlay hints and the argument picker; tooling-only, never touches the
//! compiled program.

use brink_analyzer::AnalysisResult;
use brink_db::ProjectDb;
use brink_ir::FileId;
use rowan::{TextRange, TextSize};

/// The built-in widget kind that triggers the color picker.
pub const COLOR_WIDGET_KIND: &str = "color";

/// A `hex_color` argument literal: its full span (including quotes) and the
/// bare hex value (quotes stripped, e.g. `#FF0000`).
pub struct ColorHint {
    pub start: TextSize,
    pub end: TextSize,
    pub value: String,
}

/// Color hints for every `hex_color` argument literal in `file` within `range`.
#[must_use]
pub fn color_hints(
    analysis: &AnalysisResult,
    db: &ProjectDb,
    file: FileId,
    range: TextRange,
) -> Vec<ColorHint> {
    let mut hints = Vec::new();
    for call in crate::language::calls(db, file, range) {
        let Some(meta) = resolve_callee(&call.callee, call.args.len(), analysis) else {
            continue;
        };
        for (i, arg) in call.args.iter().enumerate() {
            // Only a quoted string literal carries a color; skip a variable/expr.
            if slot_is_color(meta, i)
                && let Some(value) = quoted_hex_value(&arg.text)
            {
                hints.push(ColorHint {
                    start: arg.range.start(),
                    end: arg.range.end(),
                    value,
                });
            }
        }
    }
    hints
}

/// Resolve `callee_name` to a callable symbol with exactly `arity` params,
/// then its `SymbolMeta` (the manifest-derived type info).
fn resolve_callee<'a>(
    callee_name: &str,
    arity: usize,
    analysis: &'a AnalysisResult,
) -> Option<&'a brink_analyzer::SymbolMeta> {
    let info =
        crate::signature::callee_named(analysis, callee_name, |info| info.params.len() == arity)?;
    analysis.symbol_meta.get(&info.id)
}

fn slot_is_color(meta: &brink_analyzer::SymbolMeta, i: usize) -> bool {
    meta.params
        .get(i)
        .and_then(|rp| rp.ty.as_ref())
        .and_then(|rt| rt.widget.as_ref())
        .is_some_and(|w| w.kind == COLOR_WIDGET_KIND)
}

/// A quoted string literal's bare hex value (quotes stripped), or `None` for
/// anything else (a variable/expr, or a non-string literal).
fn quoted_hex_value(arg_text: &str) -> Option<String> {
    let trimmed = arg_text.trim();
    if trimmed.len() < 2 || !trimmed.starts_with('"') || !trimmed.ends_with('"') {
        return None;
    }
    Some(trimmed.trim_matches('"').to_string())
}

#[cfg(test)]
mod tests {
    use super::ColorHint;
    use brink_db::ProjectDb;

    fn hints(src: &str) -> Vec<ColorHint> {
        use brink_ir::{
            BaseType, ExternalKind, HostManifest, ManifestExternal, ManifestParam, SemanticTypeDef,
            TypeRef, WidgetDecl,
        };
        let mut session = ProjectDb::new();
        session.set_file("test.ink", src.to_string());
        session.set_analysis_options(brink_db::AnalysisOptions {
            host_manifest: Some(HostManifest {
                markup: Vec::new(),
                externals: vec![ManifestExternal {
                    name: "set_tint".into(),
                    params: vec![ManifestParam {
                        name: "color".into(),
                        ty: TypeRef("hex_color".into()),
                    }],
                    returns: TypeRef::default(),
                    kind: ExternalKind::Effect,
                    doc: None,

                    widgets: vec![],
                    path: Vec::new(),
                }],
                types: vec![SemanticTypeDef {
                    name: "hex_color".into(),
                    base: BaseType::String,
                    constraint: None,
                    values: None,
                    widget: Some(WidgetDecl {
                        kind: "color".into(),
                    }),
                }],
            }),
            ..session.analysis_options().clone()
        });
        let analysis = session.analysis();
        let file = session.file_id("test.ink").expect("loaded");
        super::color_hints(
            analysis,
            &session,
            file,
            rowan::TextRange::new(0.into(), rowan::TextSize::of(src)),
        )
    }

    #[test]
    fn hex_color_string_literal_yields_a_hint() {
        let h = hints("EXTERNAL set_tint(color)\n~ set_tint(\"#FF8800\")\n-> END\n");
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].value, "#FF8800");
    }

    #[test]
    fn non_hex_color_param_and_non_literal_are_skipped() {
        // A bare (non-string) arg gets no hint; a different external too.
        let h = hints("EXTERNAL set_tint(color)\n~ temp c = 1\n~ set_tint(c)\n-> END\n");
        assert!(h.is_empty());
    }

    // ── The same in `.brink` (#2359) ────────────────────────────────────

    fn native_hints(src: &str) -> Vec<ColorHint> {
        use brink_ir::{
            BaseType, ExternalKind, HostManifest, ManifestExternal, ManifestParam, SemanticTypeDef,
            TypeRef, WidgetDecl,
        };
        let mut session = ProjectDb::new();
        session.set_file("test.brink", src.to_string());
        session.set_analysis_options(brink_db::AnalysisOptions {
            host_manifest: Some(HostManifest {
                markup: Vec::new(),
                externals: vec![ManifestExternal {
                    name: "set_tint".into(),
                    params: vec![ManifestParam {
                        name: "color".into(),
                        ty: TypeRef("hex_color".into()),
                    }],
                    returns: TypeRef::default(),
                    kind: ExternalKind::Effect,
                    doc: None,

                    widgets: vec![],
                    path: Vec::new(),
                }],
                types: vec![SemanticTypeDef {
                    name: "hex_color".into(),
                    base: BaseType::String,
                    constraint: None,
                    values: None,
                    widget: Some(WidgetDecl {
                        kind: "color".into(),
                    }),
                }],
            }),
            ..session.analysis_options().clone()
        });
        let analysis = session.analysis();
        let file = session.file_id("test.brink").expect("loaded");
        super::color_hints(
            analysis,
            &session,
            file,
            rowan::TextRange::new(0.into(), rowan::TextSize::of(src)),
        )
    }

    #[test]
    fn native_hex_color_string_literal_yields_a_hint() {
        let h =
            native_hints("extern set_tint(color)\nflow main() {\n  ~ set_tint(\"#FF8800\")\n}\n");
        assert_eq!(
            h.len(),
            1,
            "{:?}",
            h.iter().map(|h| &h.value).collect::<Vec<_>>()
        );
        assert_eq!(h[0].value, "#FF8800");
    }

    #[test]
    fn native_non_hex_color_param_and_non_literal_are_skipped() {
        let h = native_hints(
            "extern set_tint(color)\nflow main() {\n  ~ let c = 1\n  ~ set_tint(c)\n}\n",
        );
        assert!(
            h.is_empty(),
            "{:?}",
            h.iter().map(|h| &h.value).collect::<Vec<_>>()
        );
    }
}
