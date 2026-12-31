use brink_analyzer::RuleSet;
use brink_ir::SymbolKind;

/// What kind of completion context the cursor is in.
#[derive(Debug)]
pub enum CompletionContext {
    /// After `->` — show divert targets.
    Divert,
    /// After `knot_name.` — show children of that knot.
    DottedPath { knot: String },
    /// Inside `{ }` — inline expression.
    InlineExpr,
    /// On a `~` logic line.
    Logic,
    /// In the code of a `.brink` file: the body of a `fn`, or a `~{ }`.
    /// Shows everything, and the built-in functions.
    Code,
    /// Inside `( )` — function arguments.
    FunctionArgs,
    /// Inside the target position of `#fn(` — the T1c creation site's first
    /// argument, which is always a statically-named function (spec §2, "the
    /// static target path — a name, never an expression"). Distinct from
    /// [`CompletionContext::FunctionArgs`] so completion offers only
    /// function-definition names here, not every value symbol in scope.
    FnTarget,
    /// Right after `@` at the start of a line, with at most a partial
    /// **first word** of the cue name typed since (`@`, `@KI`) — the native
    /// prose dialect's cue position (`docs/prose-dialect-spec.md` §5, issue
    /// #2134). Distinct from every other context: a cue name is not a
    /// [`brink_ir::SymbolInfo`] at all, so the ordinary symbol-index
    /// completion loop must not run here — the caller reads the project's
    /// harvest index instead (issue #2114/#2134's "harvest by default" —
    /// every cue completes project-wide regardless of whether any
    /// conventions handler claims it).
    ///
    /// Deliberately does **not** stay live past the name's first whitespace
    /// (review finding on #2134, blocking): a multi-word cue name (`@MARKET
    /// VENDOR`) is real (`cue_name()` scans up to `#`/`:`/newline, not
    /// whitespace), but every completion client anchors its replacement
    /// range on `\w`-only word-matching (`packages/ink-editor/src/completions.ts`'s
    /// `ctx.matchBefore(/[\w.]+/)`; `brink-lsp`'s `CompletionItem` carries no
    /// `text_edit`/`filter_text` either). Offering `CueName` mid-second-word
    /// would replace only the in-progress last word with the full harvested
    /// name, corrupting the line (`@MARKET VEN` + accept `MARKET VENDOR` →
    /// `@MARKET MARKET VENDOR`). Narrowing to the first word avoids that
    /// corruption outright; completing a cue's second word onward is future
    /// work, not this issue's scope.
    CueName,
    /// In the path of an `INCLUDE` line: complete a file to include
    /// (#3731, decision log 2026-12-04, "INCLUDE path completion lives in
    /// brink-ide and offers files not yet included"). The candidates come
    /// from [`include_path_completions`], not the symbol index.
    ///
    /// `start` is the byte offset where the path begins. A client replaces
    /// from there to the caret: a path holds `.` and `/`, which a
    /// word-based replacement would split, leaving `../a` + `b.ink` behind.
    ///
    /// An ink construct only: the native surface has no `INCLUDE`, so
    /// [`completion_position`] never gives this for a `.brink` file.
    IncludePath { start: usize },
    /// Default — show everything.
    General,
}

/// Determine the completion context by scanning backwards from the cursor.
pub fn detect_completion_context(source: &str, byte_offset: usize) -> CompletionContext {
    // Find line start.
    let line_start = source[..byte_offset].rfind('\n').map_or(0, |pos| pos + 1);
    let line_prefix = &source[line_start..byte_offset];
    let trimmed = line_prefix.trim_start();

    let is_logic_line = trimmed.starts_with('~');

    // An `INCLUDE` path is a file name, not code: none of the scans below
    // apply (its `.` would read as a dotted path). The keyword must be
    // followed by whitespace, so the caret on the keyword itself still
    // completes the keyword.
    if let Some(rest) = trimmed.strip_prefix("INCLUDE")
        && rest.starts_with(char::is_whitespace)
    {
        return CompletionContext::IncludePath {
            start: byte_offset - rest.trim_start().len(),
        };
    }

    // A cue line (issue #2134): the cursor sits right after `@` at the start
    // of the line, with at most a partial **first word** of the name typed
    // since. `cue_name()` (`brink_ir`) itself scans up to `#`/`:`/newline for
    // the raw name — a cue name may contain spaces (`@MARKET VENDOR: …`) —
    // but completion stops offering `CueName` at the first whitespace
    // (review finding on #2134, blocking): every completion client replaces
    // only the `\w`-contiguous word under the cursor, so staying "in
    // context" past a space would replace just the in-progress second word
    // with the full name and corrupt the line (see
    // [`CompletionContext::CueName`]'s own doc). `@[` is excluded so an
    // in-progress `@[convention(…)]`/`@[was(…)]` annotation is never
    // misread as a cue.
    let is_cue_line = trimmed.starts_with('@')
        && !trimmed.starts_with("@[")
        && !trimmed.contains('#')
        && !trimmed.contains(':')
        && !trimmed.contains(char::is_whitespace);

    // Scan backwards through the line prefix for context clues.
    // More specific contexts (parens, braces, divert) take priority over the
    // logic-line fallback.
    let bytes = line_prefix.as_bytes();
    let mut brace_depth: i32 = 0;
    let mut paren_depth: i32 = 0;
    // Whether a `,` was seen at the current (unmatched) paren's top level —
    // i.e. the cursor sits *after* the first argument, not in it. Only
    // matters for distinguishing `#fn(` (first-arg target position) from
    // `#fn(name, ` (an ordinary bound-argument position, ` `).
    let mut saw_comma_at_top = false;
    let mut i = bytes.len();

    while i > 0 {
        i -= 1;
        match bytes[i] {
            b'}' => brace_depth += 1,
            b'{' => {
                if brace_depth > 0 {
                    brace_depth -= 1;
                } else {
                    return CompletionContext::InlineExpr;
                }
            }
            b')' => paren_depth += 1,
            b'(' => {
                if paren_depth > 0 {
                    paren_depth -= 1;
                } else {
                    let before = &line_prefix[..i];
                    if !saw_comma_at_top && before.trim_end().ends_with("#fn") {
                        return CompletionContext::FnTarget;
                    }
                    return CompletionContext::FunctionArgs;
                }
            }
            b',' if brace_depth == 0 && paren_depth == 0 => {
                saw_comma_at_top = true;
            }
            b'>' if i > 0 && bytes[i - 1] == b'-' && brace_depth == 0 && paren_depth == 0 => {
                return CompletionContext::Divert;
            }
            b'.' if brace_depth == 0 && paren_depth == 0 => {
                // Check for identifier before the dot.
                let before_dot = &line_prefix[..i];
                let ident_start = before_dot
                    .char_indices()
                    .rev()
                    .find(|(_, c)| !c.is_alphanumeric() && *c != '_')
                    .map_or(0, |(p, c)| p + c.len_utf8());
                let knot = &before_dot[ident_start..];
                if !knot.is_empty() {
                    return CompletionContext::DottedPath {
                        knot: knot.to_owned(),
                    };
                }
            }
            _ => {}
        }
    }

    if is_cue_line {
        return CompletionContext::CueName;
    }

    if is_logic_line {
        return CompletionContext::Logic;
    }

    CompletionContext::General
}

/// The T1e `ref lvalue-path` **root** completion position
/// (`docs/t1e-spec.md` §2, issue #850) — the cursor sits right after typing
/// `ref` and at least one space, with at most a partial bare identifier
/// typed since (`heal(ref `, `heal(ref np`). Returns the partial identifier
/// typed so far (possibly empty).
///
/// `None` once a `.` or `[` has been typed — that's a path *continuation*
/// (`ref npc.`, `ref inventory[`), which needs the root's resolved
/// struct/collection shape to complete usefully. This helper only detects
/// the root position, deliberately not the continuation: "completion after
/// `ref ` where cheap" (issue #850) scopes the offer to what a pure lexical
/// scan can answer — same "cheap" contract [`detect_completion_context`]
/// itself follows — not a shape/type resolution pass.
#[must_use]
pub fn ref_arg_root_prefix(source: &str, byte_offset: usize) -> Option<String> {
    let line_start = source[..byte_offset].rfind('\n').map_or(0, |pos| pos + 1);
    let line_prefix = &source[line_start..byte_offset];

    // Walk back over the in-progress bare identifier (if any).
    let ident_start = line_prefix
        .char_indices()
        .rev()
        .find(|(_, c)| !(c.is_alphanumeric() || *c == '_'))
        .map_or(0, |(p, c)| p + c.len_utf8());
    let prefix = &line_prefix[ident_start..];
    let before = line_prefix[..ident_start].trim_end();

    if !before.ends_with("ref") {
        return None;
    }
    // Word-boundary check on "ref" itself — `prefer np` must not match.
    let ref_start = before.len() - 3;
    if ref_start > 0 {
        let prev = before.as_bytes()[ref_start - 1];
        if prev.is_ascii_alphanumeric() || prev == b'_' {
            return None;
        }
    }
    Some(prefix.to_owned())
}

/// The scope (knot/stitch) containing the cursor.
pub struct CursorScope {
    pub knot: Option<String>,
    pub stitch: Option<String>,
}

/// Determine which knot/stitch the cursor is inside.
///
/// This reads the lowered file, so it has the names that a local's
/// [`brink_ir::Scope`] has, in both languages.
#[must_use]
pub fn cursor_scope(hir: &brink_ir::HirFile, byte_offset: usize) -> CursorScope {
    let cursor = rowan::TextSize::from(u32::try_from(byte_offset).unwrap_or(u32::MAX));
    let at_cursor = |range: rowan::TextRange| range.contains_inclusive(cursor);

    let knot = hir.knots.iter().find(|k| at_cursor(k.ptr.range));
    let stitch = knot.and_then(|k| k.stitches.iter().find(|s| at_cursor(s.ptr.range)));
    CursorScope {
        knot: knot.map(|k| k.name.text.clone()),
        stitch: stitch.map(|s| s.name.text.clone()),
    }
}

/// The completion context and the scope at `byte_offset` of `file`.
///
/// [`detect_completion_context`] only reads the line up to the caret. This
/// also knows the file's language: ink has no `@NAME` cues, and `.brink` has
/// no `INCLUDE`, but has code that needs no `~` in front.
#[must_use]
pub fn completion_position(
    db: &brink_db::ProjectDb,
    file: brink_ir::FileId,
    byte_offset: usize,
) -> Option<(CompletionContext, CursorScope)> {
    let native = db.is_native(file);
    let context = match detect_completion_context(db.source(file)?, byte_offset) {
        CompletionContext::CueName if !native => CompletionContext::General,
        CompletionContext::General | CompletionContext::IncludePath { .. } if native => {
            if in_native_code(db.parse_native(file)?, byte_offset) {
                CompletionContext::Code
            } else {
                CompletionContext::General
            }
        }
        context => context,
    };
    Some((context, cursor_scope(db.hir(file)?, byte_offset)))
}

/// Whether the caret is between the braces of a `fn` or a `~{ }`.
fn in_native_code(parse: &brink_syntax_native::Parse, byte_offset: usize) -> bool {
    let root = parse.syntax();
    let caret = rowan::TextSize::from(u32::try_from(byte_offset).unwrap_or(u32::MAX));
    if caret > root.text_range().end() {
        return false;
    }
    root.token_at_offset(caret)
        .left_biased()
        .into_iter()
        .flat_map(|token| token.parent_ancestors())
        .any(|node| {
            let range = node.text_range();
            node.kind() == brink_syntax_native::SyntaxKind::STMT_BLOCK
                && range.start() < caret
                && caret < range.end()
        })
}

/// The symbols to offer, in no particular order.
///
/// Several blocks of a function can each have a variable with the same name.
/// Such a name is offered once (issue #3851).
#[must_use]
pub fn visible_symbols<'a>(
    index: &'a brink_ir::SymbolIndex,
    ctx: &CompletionContext,
    scope: &CursorScope,
) -> Vec<&'a brink_ir::SymbolInfo> {
    let (mut locals, mut visible): (Vec<_>, Vec<_>) = index
        .symbols
        .values()
        .filter(|info| is_visible_in_context(ctx, info, scope))
        .partition(|info| matches!(info.kind, SymbolKind::Param | SymbolKind::Temp));
    locals.sort_by_key(|info| (&info.name, info.range.start(), info.id));
    locals.dedup_by_key(|info| &info.name);
    visible.extend(locals);
    visible
}

/// Check whether a symbol should be shown in the given completion context.
fn is_visible_in_context(
    ctx: &CompletionContext,
    info: &brink_ir::SymbolInfo,
    scope: &CursorScope,
) -> bool {
    // Scope filter: locals are only visible if we're in their scope.
    if matches!(info.kind, SymbolKind::Param | SymbolKind::Temp)
        && let Some(ref sym_scope) = info.scope
    {
        let knot_matches = scope.knot.as_deref() == sym_scope.knot.as_deref();
        let stitch_visible =
            sym_scope.stitch.is_none() || scope.stitch.as_deref() == sym_scope.stitch.as_deref();
        if !knot_matches || !stitch_visible {
            return false;
        }
    }

    match ctx {
        CompletionContext::Divert => {
            matches!(
                info.kind,
                SymbolKind::Knot | SymbolKind::Stitch | SymbolKind::Label
            ) || (info.kind == SymbolKind::Param
                && info.param_detail.as_ref().is_some_and(|p| p.is_divert))
        }
        // Both handled separately in the caller: neither a knot's dotted
        // children nor a cue name (issue #2134 — a cue is not a
        // `SymbolInfo` at all, unlike every other context here) come from
        // the ordinary symbol-index loop this function gates.
        CompletionContext::DottedPath { .. }
        | CompletionContext::CueName
        | CompletionContext::IncludePath { .. } => false,
        CompletionContext::InlineExpr | CompletionContext::Logic => matches!(
            info.kind,
            SymbolKind::Variable
                | SymbolKind::Constant
                | SymbolKind::Param
                | SymbolKind::Temp
                | SymbolKind::List
                | SymbolKind::ListItem
                | SymbolKind::Knot
                | SymbolKind::External
        ),
        CompletionContext::FunctionArgs => matches!(
            info.kind,
            SymbolKind::Variable
                | SymbolKind::Constant
                | SymbolKind::Param
                | SymbolKind::Temp
                | SymbolKind::ListItem
        ),
        // T1c (docs/t1c-spec.md §2): `#fn`'s target must be a statically-named
        // `=== function ... ===` — the same shape `brink_analyzer::fn_values`
        // enforces as E079. Only function-tagged knots qualify; a plain knot,
        // stitch, or any value symbol is never a legal `#fn` target.
        CompletionContext::FnTarget => {
            info.kind == SymbolKind::Knot && info.detail.as_deref() == Some("function")
        }
        CompletionContext::General | CompletionContext::Code => true,
    }
}

/// The identifier being typed before `byte_offset`: the run of letters,
/// digits and `_` that ends there. Empty after a space or punctuation.
#[must_use]
pub fn typed_word(source: &str, byte_offset: usize) -> &str {
    let before = source.get(..byte_offset).unwrap_or_default();
    let start = before
        .char_indices()
        .rev()
        .take_while(|&(_, c)| c.is_alphanumeric() || c == '_')
        .last()
        .map_or(before.len(), |(i, _)| i);
    &before[start..]
}

/// How well `label` matches `typed`, the identifier before the caret, for
/// an editor whose menu shows items in the order given and narrows nothing
/// itself. Lower is better: `0` exact, `1` a prefix with case kept, `2` a
/// prefix ignoring case, `3` a substring, `4` the typed letters in order.
/// `None` when it does not match at all. Anything matches nothing typed.
#[must_use]
pub fn match_rank(typed: &str, label: &str) -> Option<u8> {
    if typed.is_empty() {
        return Some(4);
    }
    if label == typed {
        return Some(0);
    }
    if label.starts_with(typed) {
        return Some(1);
    }
    let (typed, label) = (typed.to_lowercase(), label.to_lowercase());
    if label.starts_with(&typed) {
        return Some(2);
    }
    if label.contains(&typed) {
        return Some(3);
    }
    let mut rest = label.chars();
    typed
        .chars()
        .all(|c| rest.by_ref().any(|l| l == c))
        .then_some(4)
}

/// The files an `INCLUDE` line in `including` (a project key, `/`-separated)
/// can name, as paths relative to the folder of `main`, the story's main file
/// (#3837), sorted. Every `.ink` file in
/// `files` except the including file itself, the files it already includes,
/// and the mounted `std/` (decision log 2026-12-04, "INCLUDE path completion
/// lives in brink-ide and offers files not yet included").
///
/// `start..byte_offset` of `source` is the path typed so far
/// ([`CompletionContext::IncludePath`]): only files whose relative path
/// contains it are offered, ignoring case, those it starts first. The
/// `INCLUDE` line the caret is on does not count as already including its
/// file, so completing over an existing path still offers the file it names.
#[must_use]
pub fn include_path_completions<'a>(
    including: &str,
    main: &str,
    source: &str,
    start: usize,
    byte_offset: usize,
    files: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    let typed = source
        .get(start..byte_offset)
        .unwrap_or_default()
        .to_lowercase();
    let caret_line = source[..byte_offset.min(source.len())]
        .bytes()
        .filter(|&b| b == b'\n')
        .count();
    let included: std::collections::BTreeSet<String> = source
        .lines()
        .enumerate()
        .filter(|&(line, _)| line != caret_line)
        .filter_map(|(_, text)| text.trim_start().strip_prefix("INCLUDE"))
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map(|rest| brink_db::resolve_include_path(main, rest.trim()))
        .collect();
    let mut paths: Vec<String> = files
        .into_iter()
        .filter(|file| {
            std::path::Path::new(file)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("ink"))
        })
        .filter(|file| *file != including && !file.starts_with("std/"))
        .filter(|file| !included.contains(*file))
        .map(|file| brink_db::compute_relative_path(main, file))
        .filter(|path| path.to_lowercase().contains(&typed))
        .collect();
    paths.sort_by_key(|path| (!path.to_lowercase().starts_with(&typed), path.clone()));
    paths
}

/// Whether `ctx` is a call-expression position where a T1b stdlib slice 1
/// call is legal (docs/t1b-surface-spec.md §5 — expression position only:
/// `~` lines, block statements, call arguments, condition expressions).
/// Mirrors the contexts [`is_visible_in_context`] already offers real
/// function symbols (`SymbolKind::Knot`/`External`) in: [`CompletionContext::Logic`],
/// [`CompletionContext::InlineExpr`], and [`CompletionContext::Code`].
#[must_use]
pub fn stdlib_completion_context(ctx: &CompletionContext) -> bool {
    matches!(
        ctx,
        CompletionContext::Logic | CompletionContext::InlineExpr | CompletionContext::Code
    )
}

/// Stdlib slice 1 completion candidates for `ctx` in a file with `rules`
/// (docs/t1b-surface-spec.md §5). Empty outside a call-expression position,
/// and empty in strict ink — "Names live in the brink dialect only;
/// strict-ink projects never see them" (§5). Callers
/// still need their own shadowing filter: an author-defined symbol of the
/// same name is offered too (from the ordinary symbol-index completion
/// list), matching §5's shadow-with-warning rule.
#[must_use]
pub fn stdlib_completions(
    ctx: &CompletionContext,
    rules: RuleSet,
) -> &'static [crate::stdlib::StdlibFn] {
    if rules == RuleSet::StrictInk || !stdlib_completion_context(ctx) {
        return &[];
    }
    crate::stdlib::STDLIB_FUNCTIONS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_typed_word_is_the_identifier_before_the_caret() {
        assert_eq!(typed_word("-> f1_k", 7), "f1_k");
        assert_eq!(typed_word("-> ", 3), "");
        assert_eq!(typed_word("{gold", 5), "gold");
        assert_eq!(typed_word("knot.st", 7), "st");
    }

    #[test]
    fn a_match_ranks_exact_then_prefix_then_substring_then_letters() {
        assert_eq!(match_rank("f1_k2", "f1_k2"), Some(0));
        assert_eq!(match_rank("f1_k", "f1_k2"), Some(1));
        assert_eq!(match_rank("F1_K", "f1_k2"), Some(2));
        assert_eq!(match_rank("1_k", "f1_k2"), Some(3));
        assert_eq!(match_rank("fk2", "f1_k2"), Some(4));
        assert_eq!(
            match_rank("f1_k", "f79_k3"),
            None,
            "the letters out of order"
        );
        assert_eq!(match_rank("zz", "f1_k2"), None);
        assert_eq!(match_rank("", "anything"), Some(4));
    }

    #[test]
    fn an_include_path_is_its_own_context_starting_after_the_keyword() {
        for src in ["INCLUDE ", "INCLUDE ../sha", "  INCLUDE  f0001.i"] {
            let ctx = detect_completion_context(src, src.len());
            let start = src.find("INCLUDE").expect("keyword") + "INCLUDE".len();
            let start = start + src[start..].len() - src[start..].trim_start().len();
            assert!(
                matches!(ctx, CompletionContext::IncludePath { start: s } if s == start),
                "{src:?} gave {ctx:?}"
            );
        }
        // The keyword itself, or a word that only starts with it, is not.
        for src in ["INCLUDE", "INCLUDES all"] {
            assert!(
                !matches!(
                    detect_completion_context(src, src.len()),
                    CompletionContext::IncludePath { .. }
                ),
                "{src:?}"
            );
        }
    }

    #[test]
    fn include_completion_offers_the_ink_files_not_yet_included() {
        let files = [
            "story.ink",
            "chapters/one.ink",
            "chapters/two.ink",
            "notes.txt",
            "lib.brink",
            "std/core.ink",
            "shared/util.ink",
        ];
        let source = "INCLUDE ../shared/util.ink\nINCLUDE \n";
        let caret = source.len() - 1;
        assert_eq!(
            include_path_completions(
                "chapters/one.ink",
                "chapters/one.ink",
                source,
                caret,
                caret,
                files
            ),
            ["../story.ink", "two.ink"],
            "not itself, not one it includes, not std/, only .ink"
        );
        let source = "INCLUDE shared/util.ink\nINCLUDE \n";
        let caret = source.len() - 1;
        assert_eq!(
            include_path_completions("chapters/one.ink", "story.ink", source, caret, caret, files),
            ["chapters/two.ink", "story.ink"],
            "in a story whose main file is in another folder"
        );
    }

    #[test]
    fn include_completion_narrows_to_what_was_typed() {
        let files = ["one.ink", "parts/two.ink", "parts/three.ink", "art.ink"];
        let source = "INCLUDE ART\n";
        let (start, caret) = (8, 11);
        assert_eq!(
            include_path_completions("one.ink", "one.ink", source, start, caret, files),
            ["art.ink", "parts/three.ink", "parts/two.ink"],
            "containing it, ignoring case, the ones starting with it first"
        );
        let source = "INCLUDE parts/tw\n";
        assert_eq!(
            include_path_completions("one.ink", "one.ink", source, 8, 16, files),
            ["parts/two.ink"]
        );
    }

    #[test]
    fn include_completion_still_offers_the_file_on_the_caret_line() {
        let source = "INCLUDE two.ink\n";
        assert_eq!(
            include_path_completions("one.ink", "one.ink", source, 8, 10, ["one.ink", "two.ink"]),
            ["two.ink"]
        );
    }

    #[test]
    fn context_divert() {
        let src = "-> ";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::Divert
        ));
    }

    #[test]
    fn context_divert_no_space() {
        let src = "->";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::Divert
        ));
    }

    #[test]
    fn context_divert_partial() {
        let src = "-> kno";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::Divert
        ));
    }

    #[test]
    fn context_dotted_path() {
        let src = "-> my_knot.";
        let ctx = detect_completion_context(src, src.len());
        assert!(matches!(ctx, CompletionContext::DottedPath { ref knot } if knot == "my_knot"));
    }

    #[test]
    fn context_dotted_path_no_panic_on_multibyte_delimiter() {
        // Same multibyte-delimiter hazard as `ref_arg_root_prefix`, but for
        // the dotted-path scan in `detect_completion_context`: a smart
        // apostrophe or other multibyte char sitting right before the dot's
        // preceding identifier must not panic on a non-char-boundary slice.
        for src in ["-> it’s.knot.", "-> He said—word."] {
            let _ = detect_completion_context(src, src.len());
        }
    }

    #[test]
    fn context_inline_expr() {
        let src = "Hello {";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::InlineExpr
        ));
    }

    #[test]
    fn context_inline_expr_nested() {
        let src = "Hello {x + ";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::InlineExpr
        ));
    }

    #[test]
    fn context_logic_line() {
        let src = "~ x = ";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::Logic
        ));
    }

    #[test]
    fn context_logic_line_indented() {
        let src = "    ~ temp x = ";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::Logic
        ));
    }

    #[test]
    fn context_function_args() {
        let src = "~ foo(";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::FunctionArgs
        ));
    }

    #[test]
    fn context_function_args_partial() {
        let src = "~ foo(x, ";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::FunctionArgs
        ));
    }

    // ── T1e (docs/t1e-spec.md §2, issue #850): `ref` root completion ──────

    #[test]
    fn ref_root_right_after_keyword_and_space() {
        let src = "~ heal(ref ";
        assert_eq!(ref_arg_root_prefix(src, src.len()), Some(String::new()));
    }

    #[test]
    fn ref_root_with_partial_identifier() {
        let src = "~ heal(ref np";
        assert_eq!(ref_arg_root_prefix(src, src.len()), Some("np".to_owned()));
    }

    #[test]
    fn ref_root_inside_fn_literal_bound_args() {
        // `#fn(heal, ref npc)` — the bound-arg position after the target,
        // same `CompletionContext::FunctionArgs` classification a plain
        // call's ref-argument position gets.
        let src = "~ temp f = #fn(heal, ref np";
        assert_eq!(ref_arg_root_prefix(src, src.len()), Some("np".to_owned()));
    }

    #[test]
    fn ref_root_none_without_ref_keyword() {
        let src = "~ heal(np";
        assert_eq!(ref_arg_root_prefix(src, src.len()), None);
    }

    #[test]
    fn ref_root_none_for_word_ending_in_ref() {
        // `xref` ends in the three letters "ref" but isn't the `ref`
        // keyword — the word-boundary check must reject it.
        let src = "~ heal(xref np";
        assert_eq!(ref_arg_root_prefix(src, src.len()), None);
    }

    #[test]
    fn ref_root_none_once_a_dot_continuation_has_started() {
        // `ref npc.` is a path *continuation*, not the root position — this
        // helper deliberately only answers the root ("where cheap", #850).
        let src = "~ heal(ref npc.h";
        assert_eq!(ref_arg_root_prefix(src, src.len()), None);
    }

    #[test]
    fn ref_root_none_once_a_bracket_continuation_has_started() {
        let src = "~ bump(ref inventory[";
        assert_eq!(ref_arg_root_prefix(src, src.len()), None);
    }

    #[test]
    fn ref_root_no_panic_on_multibyte_delimiter_before_identifier() {
        // A multibyte delimiter (smart apostrophe, em-dash, ellipsis) sitting
        // directly before the in-progress identifier must not panic: the
        // scan has to advance by the delimiter's real UTF-8 width, not
        // assume it's one byte.
        for src in ["~ heal(it’np", "~ heal(He said—np", "~ heal(Wait…np"] {
            let _ = ref_arg_root_prefix(src, src.len());
        }
    }

    // ── T1c-4 (#702): `#fn(` target completion (docs/t1c-spec.md §2) ─────

    #[test]
    fn context_fn_literal_target() {
        let src = "~ temp f = #fn(";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::FnTarget
        ));
    }

    #[test]
    fn context_fn_literal_target_partial_name() {
        let src = "~ temp f = #fn(hea";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::FnTarget
        ));
    }

    #[test]
    fn context_fn_literal_bound_arg_is_ordinary_function_args() {
        // Past the first comma — a bound-argument position, not the target.
        let src = "~ temp f = #fn(heal, ";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::FunctionArgs
        ));
    }

    #[test]
    fn context_plain_call_is_not_fn_target() {
        // An ordinary call — `#fn` specifically gates this, not just any
        // trailing `fn`-like identifier.
        let src = "~ temp f = heal(";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::FunctionArgs
        ));
    }

    #[test]
    fn fn_target_context_offers_only_function_definitions() {
        let scope = CursorScope {
            knot: None,
            stitch: None,
        };
        let function_knot = brink_ir::SymbolInfo {
            kind: SymbolKind::Knot,
            file: brink_ir::FileId(0),
            range: rowan::TextRange::new(0.into(), 1.into()),
            id: brink_format::DefinitionId::new(brink_format::DefinitionTag::Address, 1),
            name: "heal".to_owned(),
            params: vec![],
            detail: Some("function".to_owned()),
            scope: None,
            param_detail: None,
            module: None,
            visibility: brink_ir::Visibility::Public,
        };
        let plain_knot = brink_ir::SymbolInfo {
            detail: None,
            ..function_knot.clone()
        };
        let variable = brink_ir::SymbolInfo {
            kind: SymbolKind::Variable,
            detail: None,
            ..function_knot.clone()
        };
        assert!(is_visible_in_context(
            &CompletionContext::FnTarget,
            &function_knot,
            &scope
        ));
        assert!(!is_visible_in_context(
            &CompletionContext::FnTarget,
            &plain_knot,
            &scope
        ));
        assert!(!is_visible_in_context(
            &CompletionContext::FnTarget,
            &variable,
            &scope
        ));
    }

    // ── Cue name completion (issue #2134) ───────────────────────────────

    #[test]
    fn context_cue_name_right_after_at() {
        let src = "@";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::CueName
        ));
    }

    #[test]
    fn context_cue_name_partial() {
        let src = "@KI";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::CueName
        ));
    }

    #[test]
    fn context_cue_name_stops_at_first_word_boundary() {
        // `cue_name()` itself scans up to `#`/`:`/newline — a declared cue
        // name may contain spaces (`@MARKET VENDOR: …`) — but completion
        // deliberately does NOT stay in `CueName` context past the first
        // word (review finding on #2134, blocking): every completion client
        // replaces only the `\w`-contiguous word under the cursor, so
        // offering `CueName` while typing a second word would replace just
        // that word with the full harvested name and corrupt the line
        // (`@MARKET VEN` + accept `MARKET VENDOR` -> `@MARKET MARKET
        // VENDOR`). See `CompletionContext::CueName`'s own doc.
        let src = "@MARKET VEN";
        assert!(!matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::CueName
        ));
    }

    #[test]
    fn context_cue_name_indented() {
        let src = "    @KI";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::CueName
        ));
    }

    #[test]
    fn context_cue_name_stops_at_colon() {
        // Past the colon is the compact form's payload text, not the name.
        let src = "@VENDOR: Something for the";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::General
        ));
    }

    #[test]
    fn context_cue_name_stops_at_hash() {
        // Past the `#` is the tag payload (`@KID #(v.o.)`), not the name —
        // the open paren there is a separate, already-handled function-args
        // context, not cue-name completion.
        let src = "@KID #(v.o";
        assert!(!matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::CueName
        ));
    }

    #[test]
    fn context_cue_name_not_confused_with_annotation() {
        // `@[convention(…)]`/`@[was(…)]` are a different `@[…]` grammar
        // entirely — must never be misread as an in-progress cue name.
        let src = "@[conv";
        assert!(!matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::CueName
        ));
    }

    #[test]
    fn cue_name_context_offers_nothing_from_the_ordinary_symbol_loop() {
        let scope = CursorScope {
            knot: None,
            stitch: None,
        };
        let any_symbol = brink_ir::SymbolInfo {
            kind: SymbolKind::Variable,
            file: brink_ir::FileId(0),
            range: rowan::TextRange::new(0.into(), 1.into()),
            id: brink_format::DefinitionId::new(brink_format::DefinitionTag::Address, 1),
            name: "gold".to_owned(),
            params: vec![],
            detail: None,
            scope: None,
            param_detail: None,
            module: None,
            visibility: brink_ir::Visibility::Public,
        };
        assert!(!is_visible_in_context(
            &CompletionContext::CueName,
            &any_symbol,
            &scope
        ));
    }

    #[test]
    fn context_general() {
        let src = "Hello world ";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::General
        ));
    }

    #[test]
    fn context_closed_braces_is_general() {
        // Braces are balanced — not inside an expression.
        let src = "{x} and then ";
        assert!(matches!(
            detect_completion_context(src, src.len()),
            CompletionContext::General
        ));
    }

    fn scope_at(src: &str, offset: usize) -> CursorScope {
        let mut db = brink_db::ProjectDb::new();
        let file = db.set_file("main.ink", src.to_owned());
        cursor_scope(db.hir(file).expect("a lowered file"), offset)
    }

    #[test]
    fn cursor_scope_in_knot() {
        let src = "=== my_knot ===\nSome text\n";
        let offset = src.find("Some").unwrap_or(src.len());
        let scope = scope_at(src, offset);
        assert_eq!(scope.knot.as_deref(), Some("my_knot"));
        assert!(scope.stitch.is_none());
    }

    #[test]
    fn cursor_scope_in_stitch() {
        let src = "=== my_knot ===\n= my_stitch\nSome text\n";
        let offset = src.find("Some").unwrap_or(src.len());
        let scope = scope_at(src, offset);
        assert_eq!(scope.knot.as_deref(), Some("my_knot"));
        assert_eq!(scope.stitch.as_deref(), Some("my_stitch"));
    }

    #[test]
    fn cursor_scope_top_level() {
        let src = "Some text before any knot\n";
        let scope = scope_at(src, 5);
        assert!(scope.knot.is_none());
        assert!(scope.stitch.is_none());
    }

    // ── Stdlib slice 1 completion (#589) ────────────────────────────────

    #[test]
    fn stdlib_completions_offered_in_brink_dialect_logic_context() {
        let items = stdlib_completions(&CompletionContext::Logic, RuleSet::ExtendedInk);
        assert_eq!(items.len(), 8, "all eight stdlib names: {items:?}");
    }

    #[test]
    fn stdlib_completions_offered_in_brink_dialect_inline_expr_context() {
        let items = stdlib_completions(&CompletionContext::InlineExpr, RuleSet::ExtendedInk);
        assert_eq!(items.len(), 8);
    }

    #[test]
    fn stdlib_completions_never_offered_in_strict_ink() {
        for ctx in [CompletionContext::Logic, CompletionContext::InlineExpr] {
            let items = stdlib_completions(&ctx, RuleSet::StrictInk);
            assert!(items.is_empty(), "strict-ink must never see stdlib names");
        }
    }

    #[test]
    fn stdlib_completions_empty_outside_call_expression_contexts() {
        for ctx in [
            CompletionContext::Divert,
            CompletionContext::General,
            CompletionContext::FunctionArgs,
        ] {
            let items = stdlib_completions(&ctx, RuleSet::ExtendedInk);
            assert!(
                items.is_empty(),
                "stdlib calls aren't offered outside Logic/InlineExpr: {ctx:?} -> {items:?}",
            );
        }
    }
}
