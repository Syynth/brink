use std::fmt::Write as _;

use brink_analyzer::AnalysisResult;

use crate::find_call_context;

/// A parameter label.
pub struct ParamLabel {
    pub label: String,
}

/// Signature help information for a function call.
pub struct SignatureInfo {
    pub label: String,
    pub documentation: Option<String>,
    pub parameters: Vec<ParamLabel>,
    pub active_parameter: u32,
}

/// Compute signature help at the given byte offset.
pub fn signature_help(
    analysis: &AnalysisResult,
    source: &str,
    byte_offset: usize,
) -> Option<SignatureInfo> {
    let (func_name, active_param) = find_call_context(source, byte_offset)?;

    // Look up the function in the symbol index
    let info = callee_named(analysis, &func_name, |info| !info.params.is_empty())?;

    // Host-manifest enrichment: typed params / return / doc for externals.
    let meta = analysis.symbol_meta.get(&info.id);

    let param_labels: Vec<ParamLabel> = info
        .params
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut label = if p.is_ref {
                format!("ref {}", p.name)
            } else if p.is_divert {
                format!("-> {}", p.name)
            } else {
                p.name.clone()
            };
            if let Some(ty) = meta
                .and_then(|m| m.params.get(i))
                .and_then(|rp| rp.ty.as_ref())
            {
                let _ = write!(label, ": {}", crate::hover::honest_type_display(ty));
            }
            ParamLabel { label }
        })
        .collect();

    let ret = meta
        .and_then(|m| m.returns.as_ref())
        .map_or(String::new(), |t| {
            format!(" -> {}", crate::hover::honest_type_display(t))
        });

    let signature_label = format!(
        "{}({}){ret}",
        func_name,
        param_labels
            .iter()
            .map(|p| p.label.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );

    #[expect(
        clippy::cast_possible_truncation,
        reason = "active param index fits in u32"
    )]
    let active = active_param.min(info.params.len().saturating_sub(1)) as u32;

    Some(SignatureInfo {
        label: signature_label,
        documentation: meta
            .and_then(|m| m.doc.clone())
            .or_else(|| info.detail.clone()),
        parameters: param_labels,
        active_parameter: active,
    })
}

/// Like [`signature_help`], but additionally recognizes a call to a T1b
/// stdlib slice 1 function (docs/t1b-surface-spec.md §5) when no analyzer
/// symbol resolves the name — except in strict ink, mirroring
/// [`crate::completion::stdlib_completions`]. An author-defined symbol of the same name
/// always wins (checked first, via the same lookup [`signature_help`] uses),
/// matching §5's shadow-with-warning rule.
///
/// A mutator's first parameter renders as `name: lvalue` (§5's
/// lvalue-mutator rule), producing e.g. `push(a: lvalue, v)` for `push` —
/// the exact shape docs/t1b-surface-spec.md §5 and the issue text call out.
#[must_use]
pub fn signature_help_with_builtins(
    analysis: &AnalysisResult,
    source: &str,
    byte_offset: usize,
    rules: brink_db::RuleSet,
) -> Option<SignatureInfo> {
    if let Some(sig) = signature_help(analysis, source, byte_offset) {
        return Some(sig);
    }
    if rules == brink_db::RuleSet::StrictInk {
        return None;
    }
    let (func_name, active_param) = find_call_context(source, byte_offset)?;
    let f = crate::stdlib::stdlib_fn(&func_name)?;

    let parameters: Vec<ParamLabel> = f
        .params
        .iter()
        .map(|p| ParamLabel { label: p.label() })
        .collect();

    #[expect(
        clippy::cast_possible_truncation,
        reason = "active param index fits in u32"
    )]
    let active = active_param.min(f.params.len().saturating_sub(1)) as u32;

    Some(SignatureInfo {
        label: f.signature_label(),
        documentation: Some(f.doc.to_owned()),
        parameters,
        active_parameter: active,
    })
}

/// The callable a call to `name` resolves to for tooling, among those
/// `accept` allows: a knot, stitch or `EXTERNAL`, and an `EXTERNAL` before
/// an ink function of the same name. Ink lets an external carry such a
/// function as its fallback, and the host manifest's types and values
/// belong to the external — the fallback has none, so picking it would
/// lose them. Otherwise the index's own order, so the answer is stable.
pub(crate) fn callee_named<'a>(
    analysis: &'a AnalysisResult,
    name: &str,
    accept: impl Fn(&brink_ir::SymbolInfo) -> bool,
) -> Option<&'a brink_ir::SymbolInfo> {
    analysis
        .index
        .by_name
        .get(name)?
        .iter()
        .filter_map(|id| analysis.index.symbols.get(id))
        .filter(|info| {
            matches!(
                info.kind,
                brink_ir::SymbolKind::Knot
                    | brink_ir::SymbolKind::Stitch
                    | brink_ir::SymbolKind::External
            ) && accept(info)
        })
        .min_by_key(|info| info.kind != brink_ir::SymbolKind::External)
}

/// One pickable value for an argument (Tier 3 static value source, #174).
pub struct ArgumentValueCompletion {
    /// The literal inserted into source (e.g. `"5"`).
    pub value: String,
    /// The display label (e.g. `"HarborGate"`).
    pub label: String,
    /// Optional secondary text (e.g. `"Switch #5"`).
    pub detail: Option<String>,
}

/// Pickable values for the argument at `byte_offset` (#174): if the cursor is
/// inside a call whose active parameter has a value source, return its labelled
/// items — `static` items from the manifest, or `host` items from the pushed
/// cache (`host_values`, empty/`None` when no host is attached). A type with
/// no value source but an `enum` constraint offers the enum's members, as
/// string literals — the same closed set E042 checks against. Empty for a
/// non-value param. Reuses the same call-site → semantic-type join point as
/// [`signature_help`].
#[must_use]
pub fn argument_value_completions(
    analysis: &AnalysisResult,
    source: &str,
    byte_offset: usize,
    host_values: Option<&crate::HostValues>,
) -> Vec<ArgumentValueCompletion> {
    let Some((func_name, active_param)) = find_call_context(source, byte_offset) else {
        return Vec::new();
    };
    let Some(info) = callee_named(analysis, &func_name, |info| !info.params.is_empty()) else {
        return Vec::new();
    };
    let Some(rt) = analysis
        .symbol_meta
        .get(&info.id)
        .and_then(|m| m.params.get(active_param))
        .and_then(|rp| rp.ty.as_ref())
    else {
        return Vec::new();
    };
    // A string type's items may be written bare (`rain`) — the value-label
    // hint already matches them against the quoted literal — so what is
    // written is quoted, whichever way the host wrote it.
    let is_string = rt.base == Some(brink_ir::BaseType::String);
    let to_completion = |it: &brink_ir::ValueItem| ArgumentValueCompletion {
        value: if is_string && !it.value.starts_with('"') {
            format!("\"{}\"", it.value)
        } else {
            it.value.clone()
        },
        label: it.label.clone(),
        detail: it.detail.clone(),
    };
    match rt.values.as_ref() {
        Some(brink_ir::ValueSource::Static { items }) => items.iter().map(to_completion).collect(),
        Some(brink_ir::ValueSource::Host) => host_values
            .and_then(|hv| hv.get(&rt.name))
            .map_or_else(Vec::new, |items| items.iter().map(to_completion).collect()),
        None => match &rt.constraint {
            // A member holding a double quote can't be written as a plain
            // literal, so it is left out rather than offered broken.
            Some(brink_ir::Constraint::Enum { values }) => values
                .iter()
                .filter(|v| !v.contains('"'))
                .map(|v| ArgumentValueCompletion {
                    value: format!("\"{v}\""),
                    label: v.clone(),
                    detail: None,
                })
                .collect(),
            _ => Vec::new(),
        },
    }
}

#[cfg(test)]
mod tests {
    use brink_db::ProjectDb;

    use super::{signature_help, signature_help_with_builtins};

    #[test]
    fn signature_help_shows_inline_types() {
        let src = "/// @param item {bool}\n/// @returns {bool}\nEXTERNAL holds(item)\n~ temp x = holds(true)\n-> END\n";
        let mut session = ProjectDb::new();
        session.set_file("test.ink", src.to_string());
        let analysis = session.analysis();

        let offset = src.find("holds(true)").expect("call present") + 6; // inside parens
        let sig = signature_help(analysis, src, offset).expect("signature");
        assert!(sig.label.contains("item: bool"), "label: {}", sig.label);
        assert!(sig.label.contains("-> bool"), "label: {}", sig.label);
    }

    #[test]
    fn signature_help_shows_function_knot_doc_and_types() {
        let src = "\
/// Damage roll for an attack.
/// @param weapon {int}
/// @returns {int}
== function damage(weapon) ==
~ return weapon
== main ==
~ temp x = damage(3)
-> END
";
        let mut session = ProjectDb::new();
        session.set_file("test.ink", src.to_string());
        let analysis = session.analysis();

        let offset = src.find("damage(3)").expect("call present") + 7; // inside parens
        let sig = signature_help(analysis, src, offset).expect("signature");
        assert!(sig.label.contains("weapon: int"), "label: {}", sig.label);
        assert!(sig.label.contains("-> int"), "label: {}", sig.label);
        assert_eq!(
            sig.documentation.as_deref(),
            Some("Damage roll for an attack.")
        );
    }

    #[test]
    fn argument_value_completions_for_static_source() {
        use brink_ir::{
            BaseType, ExternalKind, HostManifest, ManifestExternal, ManifestParam, SemanticTypeDef,
            TypeRef, ValueItem, ValueSource,
        };

        let src = "EXTERNAL set_switch(id, on)\n~ set_switch(5, true)\n-> END\n";
        let mut session = ProjectDb::new();
        session.set_file("test.ink", src.to_string());
        session.set_analysis_options(brink_db::AnalysisOptions {
            host_manifest: Some(HostManifest {
                markup: Vec::new(),
                externals: vec![ManifestExternal {
                    name: "set_switch".into(),
                    params: vec![
                        ManifestParam {
                            name: "id".into(),
                            ty: TypeRef("switch_id".into()),
                        },
                        ManifestParam {
                            name: "on".into(),
                            ty: TypeRef("bool".into()),
                        },
                    ],
                    returns: TypeRef::default(),
                    kind: ExternalKind::Effect,
                    doc: None,

                    widgets: vec![],
                    path: Vec::new(),
                }],
                types: vec![SemanticTypeDef {
                    name: "switch_id".into(),
                    base: BaseType::Int,
                    constraint: None,
                    values: Some(ValueSource::Static {
                        items: vec![
                            ValueItem {
                                value: "5".into(),
                                label: "HarborGate".into(),
                                detail: Some("Switch #5".into()),
                            },
                            ValueItem {
                                value: "9".into(),
                                label: "Vault".into(),
                                detail: None,
                            },
                        ],
                    }),
                    widget: None,
                }],
            }),
            ..session.analysis_options().clone()
        });
        let analysis = session.analysis();

        // Cursor in the first arg slot (id: switch_id) → the labelled values.
        let id_offset = src.find("set_switch(").expect("call") + "set_switch(".len();
        let values = super::argument_value_completions(analysis, src, id_offset, None);
        assert_eq!(values.len(), 2, "two switch values");
        assert_eq!(values[0].label, "HarborGate");
        assert_eq!(values[0].value, "5");
        assert_eq!(values[0].detail.as_deref(), Some("Switch #5"));

        // Cursor in the second arg slot (on: bool — no value source) → empty.
        let on_offset = src.find("true").expect("second arg");
        assert!(super::argument_value_completions(analysis, src, on_offset, None).is_empty());
    }

    /// A type with an `enum` constraint and no value source offers the
    /// enum's members — the closed set E042 checks — as string literals.
    #[test]
    fn argument_value_completions_for_an_enum_constraint() {
        use brink_ir::{
            BaseType, Constraint, ExternalKind, HostManifest, ManifestExternal, ManifestParam,
            SemanticTypeDef, TypeRef,
        };

        let src = "EXTERNAL face(dir)\n~ face(\"north\")\n-> END\n";
        let mut session = ProjectDb::new();
        session.set_file("test.ink", src.to_string());
        session.set_analysis_options(brink_db::AnalysisOptions {
            host_manifest: Some(HostManifest {
                markup: Vec::new(),
                externals: vec![ManifestExternal {
                    name: "face".into(),
                    params: vec![ManifestParam {
                        name: "dir".into(),
                        ty: TypeRef("direction".into()),
                    }],
                    returns: TypeRef::default(),
                    kind: ExternalKind::Effect,
                    doc: None,
                    widgets: vec![],
                    path: Vec::new(),
                }],
                types: vec![SemanticTypeDef {
                    name: "direction".into(),
                    base: BaseType::String,
                    constraint: Some(Constraint::Enum {
                        values: vec!["north".into(), "south".into(), "say \"hi\"".into()],
                    }),
                    values: None,
                    widget: None,
                }],
            }),
            ..session.analysis_options().clone()
        });
        let analysis = session.analysis();
        let offset = src.find("face(\"").expect("call") + "face(".len();
        let values = super::argument_value_completions(analysis, src, offset, None);
        let got: Vec<(&str, &str)> = values
            .iter()
            .map(|v| (v.label.as_str(), v.value.as_str()))
            .collect();
        assert_eq!(
            got,
            [("north", "\"north\""), ("south", "\"south\"")],
            "the members, quoted; one with a quote in it is left out"
        );
    }

    /// A string type's static items written bare complete as quoted
    /// literals; one already quoted is left as it is.
    #[test]
    fn a_string_types_values_complete_quoted() {
        use brink_ir::{
            BaseType, ExternalKind, HostManifest, ManifestExternal, ManifestParam, SemanticTypeDef,
            TypeRef, ValueItem, ValueSource,
        };

        let src = "EXTERNAL set_weather(kind)\n~ set_weather(\"rain\")\n-> END\n";
        let mut session = ProjectDb::new();
        session.set_file("test.ink", src.to_string());
        let item = |value: &str, label: &str| ValueItem {
            value: value.into(),
            label: label.into(),
            detail: None,
        };
        session.set_analysis_options(brink_db::AnalysisOptions {
            host_manifest: Some(HostManifest {
                markup: Vec::new(),
                externals: vec![ManifestExternal {
                    name: "set_weather".into(),
                    params: vec![ManifestParam {
                        name: "kind".into(),
                        ty: TypeRef("weather".into()),
                    }],
                    returns: TypeRef::default(),
                    kind: ExternalKind::Presentation,
                    doc: None,
                    widgets: vec![],
                    path: Vec::new(),
                }],
                types: vec![SemanticTypeDef {
                    name: "weather".into(),
                    base: BaseType::String,
                    constraint: None,
                    values: Some(ValueSource::Static {
                        items: vec![item("rain", "Rain"), item("\"fog\"", "Fog")],
                    }),
                    widget: None,
                }],
            }),
            ..session.analysis_options().clone()
        });
        let analysis = session.analysis();
        let offset = src.find("weather(\"").expect("call") + "weather(".len();
        let values: Vec<String> = super::argument_value_completions(analysis, src, offset, None)
            .into_iter()
            .map(|v| v.value)
            .collect();
        assert_eq!(values, ["\"rain\"", "\"fog\""]);
    }

    /// An `EXTERNAL` with an ink fallback function of the same name is
    /// still described by the host manifest: signature help, argument
    /// values and the value-label hint all read the external's types, not
    /// the fallback's (which has none).
    #[test]
    fn an_external_with_an_ink_fallback_keeps_its_manifest_types() {
        use brink_ir::{
            BaseType, ExternalKind, HostManifest, ManifestExternal, ManifestParam, SemanticTypeDef,
            TypeRef, ValueItem, ValueSource,
        };

        let src = "EXTERNAL set_weather(kind)\n=== function set_weather(kind)\n~ return\n=== start ===\n~ set_weather(\"rain\")\n-> END\n";
        let mut session = ProjectDb::new();
        session.set_file("test.ink", src.to_string());
        session.set_analysis_options(brink_db::AnalysisOptions {
            host_manifest: Some(HostManifest {
                markup: Vec::new(),
                externals: vec![ManifestExternal {
                    name: "set_weather".into(),
                    params: vec![ManifestParam {
                        name: "kind".into(),
                        ty: TypeRef("weather".into()),
                    }],
                    returns: TypeRef::default(),
                    kind: ExternalKind::Presentation,
                    doc: None,
                    widgets: vec![],
                    path: Vec::new(),
                }],
                types: vec![SemanticTypeDef {
                    name: "weather".into(),
                    base: BaseType::String,
                    constraint: None,
                    values: Some(ValueSource::Static {
                        items: vec![ValueItem {
                            value: "rain".into(),
                            label: "Rain".into(),
                            detail: None,
                        }],
                    }),
                    widget: None,
                }],
            }),
            ..session.analysis_options().clone()
        });
        let analysis = session.analysis();
        let offset = src.find("~ set_weather(\"").expect("call") + "~ set_weather(".len();

        let sig = super::signature_help(analysis, src, offset).expect("a signature");
        assert!(
            sig.label.contains("kind: weather"),
            "the external's type: {}",
            sig.label
        );
        let values = super::argument_value_completions(analysis, src, offset, None);
        assert_eq!(values.len(), 1, "the external's values");

        let id = session.file_id("test.ink").expect("file");
        let whole = rowan::TextRange::new(
            0.into(),
            rowan::TextSize::from(u32::try_from(src.len()).expect("small")),
        );
        let hints = crate::inlay_hints::inlay_hints(analysis, &session, id, whole, None);
        assert!(
            hints.iter().any(|h| h.label.contains("Rain")),
            "the value label: {:?}",
            hints.iter().map(|h| &h.label).collect::<Vec<_>>()
        );
    }

    #[test]
    fn argument_value_completions_from_host_cache() {
        use brink_ir::{
            BaseType, ExternalKind, HostManifest, ManifestExternal, ManifestParam, SemanticTypeDef,
            TypeRef, ValueItem, ValueSource,
        };

        let src = "EXTERNAL give_item(id)\n~ give_item(0)\n-> END\n";
        let mut session = ProjectDb::new();
        session.set_file("test.ink", src.to_string());
        // `item_id` is a HOST-source type — its values come from the cache, not
        // the manifest.
        session.set_analysis_options(brink_db::AnalysisOptions {
            host_manifest: Some(HostManifest {
                markup: Vec::new(),
                externals: vec![ManifestExternal {
                    name: "give_item".into(),
                    params: vec![ManifestParam {
                        name: "id".into(),
                        ty: TypeRef("item_id".into()),
                    }],
                    returns: TypeRef::default(),
                    kind: ExternalKind::Effect,
                    doc: None,

                    widgets: vec![],
                    path: Vec::new(),
                }],
                types: vec![SemanticTypeDef {
                    name: "item_id".into(),
                    base: BaseType::Int,
                    constraint: None,
                    values: Some(ValueSource::Host),
                    widget: None,
                }],
            }),
            ..session.analysis_options().clone()
        });

        let id_offset = src.find("give_item(").expect("call") + "give_item(".len();

        // With no host values pushed, the host source yields nothing.
        {
            let analysis = session.analysis();
            assert!(
                super::argument_value_completions(
                    analysis,
                    src,
                    id_offset,
                    Some(&crate::HostValues::new())
                )
                .is_empty(),
                "no host values pushed yet",
            );
        }

        // After the host pushes a snapshot, the picker serves it.
        let host_values = crate::HostValues::from([(
            "item_id".to_string(),
            vec![
                ValueItem {
                    value: "0".into(),
                    label: "Potion".into(),
                    detail: None,
                },
                ValueItem {
                    value: "1".into(),
                    label: "Ether".into(),
                    detail: Some("MP".into()),
                },
            ],
        )]);
        let analysis = session.analysis();
        let values =
            super::argument_value_completions(analysis, src, id_offset, Some(&host_values));
        assert_eq!(values.len(), 2);
        assert_eq!(values[0].label, "Potion");
        assert_eq!(values[1].value, "1");
    }

    // ── Stdlib slice 1 signature help (#589) ────────────────────────────

    #[test]
    fn stdlib_mutator_signature_help_shows_lvalue_rule_in_brink_dialect() {
        let src = "~ push(inventory, \"sword\")\n-> END\n";
        let mut session = ProjectDb::new();
        session.set_file("test.ink", src.to_string());
        let analysis = session.analysis();

        let offset = src.find("push(").expect("call present") + "push(".len();
        let sig =
            signature_help_with_builtins(analysis, src, offset, brink_db::RuleSet::ExtendedInk)
                .expect("stdlib signature help");
        assert_eq!(sig.label, "push(a: lvalue, v)");
        assert_eq!(sig.parameters[0].label, "a: lvalue");
        assert_eq!(sig.parameters[1].label, "v");
        assert_eq!(sig.active_parameter, 0);
    }

    #[test]
    fn stdlib_signature_help_tracks_active_parameter() {
        let src = "~ insert(m, \"k\", 1)\n-> END\n";
        let mut session = ProjectDb::new();
        session.set_file("test.ink", src.to_string());
        let analysis = session.analysis();

        let offset = src.find("\"k\"").expect("second arg present");
        let sig =
            signature_help_with_builtins(analysis, src, offset, brink_db::RuleSet::ExtendedInk)
                .expect("stdlib signature help");
        assert_eq!(sig.label, "insert(x: lvalue, k_or_i, v)");
        assert_eq!(sig.active_parameter, 1);
    }

    #[test]
    fn stdlib_signature_help_never_offered_in_strict_ink() {
        let src = "~ push(inventory, \"sword\")\n-> END\n";
        let mut session = ProjectDb::new();
        session.set_file("test.ink", src.to_string());
        let analysis = session.analysis();

        let offset = src.find("push(").expect("call present") + "push(".len();
        assert!(
            signature_help_with_builtins(analysis, src, offset, brink_db::RuleSet::StrictInk)
                .is_none(),
            "strict-ink must never see stdlib signature help"
        );
    }

    #[test]
    fn author_defined_function_shadows_stdlib_signature_help() {
        // A user-defined `push` knot must win over the stdlib fallback,
        // exactly like `signature_help` already resolves it — the dialect
        // fallback only kicks in when nothing resolved.
        let src = "\
== function push(a, v) ==
~ return a
== main ==
~ temp x = push(1, 2)
-> END
";
        let mut session = ProjectDb::new();
        session.set_file("test.ink", src.to_string());
        let analysis = session.analysis();

        let offset = src.rfind("push(1, 2)").expect("call present") + "push(".len();
        let sig =
            signature_help_with_builtins(analysis, src, offset, brink_db::RuleSet::ExtendedInk)
                .expect("signature help");
        assert_eq!(
            sig.label, "push(a, v)",
            "the user's own push, not the stdlib mutator"
        );
    }
}
