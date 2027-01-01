use crate::SyntaxKind::{
    self, AMP, BACKSLASH, BANG, BLOCK_COMMENT, BRANCH_CONTENT, BRANCHLESS_COND_BODY, COLON,
    CONDITIONAL_WITH_EXPR, DIVERT, DOLLAR, ELSE_BRANCH, EOF, ESCAPE, GLUE, GLUE_NODE, HASH,
    IMPLICIT_SEQUENCE, INLINE_BRANCHES_COND, INLINE_BRANCHES_SEQ, INLINE_LOGIC, INNER_EXPRESSION,
    KW_CYCLE, KW_ELSE, KW_ONCE, KW_SHUFFLE, KW_STOPPING, L_BRACE, LINE_COMMENT, MINUS,
    MULTILINE_BLOCK, MULTILINE_BRANCH_BODY, MULTILINE_BRANCH_COND, MULTILINE_BRANCH_SEQ,
    MULTILINE_BRANCHES_COND, MULTILINE_BRANCHES_SEQ, MULTILINE_CONDITIONAL, NEWLINE, PIPE, PLUS,
    R_BRACE, SEQUENCE_SYMBOL_ANNOTATION, SEQUENCE_WITH_ANNOTATION, SEQUENCE_WORD_ANNOTATION, STAR,
    TEXT, THREAD, TILDE, TUNNEL_ONWARDS, WHITESPACE,
};

use super::Parser;

/// Parse inline logic: `{ inner_logic }`.
///
/// This is the primary entry point called from content and choice parsers.
///
/// ```text
/// inline_logic = { "{" ~ inner_logic ~ "}" }
/// ```
pub(crate) fn inline_logic(p: &mut Parser<'_, '_>) {
    p.skip_ws(); // flush trivia to the parent before starting the node
    p.start_node(INLINE_LOGIC);
    let delimiter = p.brace_scan();
    p.bump(); // L_BRACE

    if p.at_depth_limit() {
        p.error("nesting depth limit exceeded".into());
        // Skip tokens until the matching `}` or EOF to recover.
        let mut depth = 1u32;
        while !p.at_eof() && depth > 0 {
            match p.current() {
                L_BRACE => {
                    depth += 1;
                    p.bump();
                }
                R_BRACE => {
                    depth -= 1;
                    if depth > 0 {
                        p.bump();
                    }
                }
                _ => p.bump(),
            }
        }
        if p.current() == R_BRACE {
            p.bump();
        }
        p.finish_node();
        return;
    }

    p.depth += 1;
    let delimiter = if delimiter == EOF && p.relex_as_sequence() {
        PIPE
    } else {
        delimiter
    };
    p.skip_ws();

    inner_logic(p, delimiter);

    p.skip_ws();
    if p.current() == R_BRACE {
        p.bump();
    } else if !p.at_eof() {
        p.error("expected `}`".into());
    }
    p.depth -= 1;
    p.finish_node();
}

/// Parse a multiline block: `{ NEWLINE ... }`.
///
/// This is the statement-level form that spans multiple lines.
///
/// ```text
/// multiline_block = { "{" ~ NEWLINE ~ inner_logic_multiline ~ "}" }
/// ```
pub(crate) fn multiline_block(p: &mut Parser<'_, '_>) {
    p.skip_ws(); // flush trivia to the parent before starting the node
    p.start_node(MULTILINE_BLOCK);
    p.bump(); // L_BRACE
    p.skip_ws();

    // Consume the newline that makes this a multiline block
    if p.at(NEWLINE) {
        p.bump();
    }
    skip_blank_lines(p);

    // inner_logic_multiline: sequence_with_annotation | multiline_conditional_bare | conditional_with_expr
    if at_sequence_annotation(p) {
        sequence_with_annotation(p);
    } else if at_multiline_branch_start(p) {
        // multiline_conditional_bare (branches without a leading expression)
        multiline_branches_cond(p);
    } else {
        // conditional_with_expr (expression followed by `:`)
        conditional_with_expr_standalone(p);
    }

    p.skip_ws();
    skip_blank_lines(p);
    if p.current() == R_BRACE {
        p.bump();
    } else if !p.at_eof() {
        p.error("expected `}` to close multiline block".into());
    }
    p.finish_node();
}

/// 5-way dispatch for inner logic inside `{...}`.
///
/// `delimiter` is [`Parser::brace_scan`] at the opening `{`: whether `PIPE` or
/// `COLON` appears first at depth-0 inside this brace pair.
///
/// ```text
/// inner_logic = {
///     sequence_with_annotation
///   | conditional_with_expr
///   | multiline_conditional
///   | implicit_sequence
///   | inner_expression
/// }
/// ```
fn inner_logic(p: &mut Parser<'_, '_>, delimiter: SyntaxKind) {
    // 1. sequence_with_annotation: starts with annotation symbol or keyword
    if at_sequence_annotation(p) {
        sequence_with_annotation(p);
        return;
    }

    // 2. multiline_conditional: starts with NEWLINE
    if p.current() == NEWLINE {
        multiline_conditional(p);
        return;
    }

    // `{He said: no|yes}`: what's before the `:` isn't a condition, so it's
    // text and the `|` separates branches.
    let is_sequence = delimiter == PIPE
        || (delimiter == COLON
            && p.current() != COLON
            && pipe_ahead(p)
            && !super::expression::expression_then_colon(p));
    if is_sequence {
        // Implicit sequence: {branch|branch|...}
        // Parse first branch as content (not expression) so sentences work.
        p.start_node(IMPLICIT_SEQUENCE);
        branch_content(p); // first branch
        while p.current() == PIPE {
            p.skip_ws();
            p.bump(); // PIPE
            branch_content(p);
        }
        p.finish_node();
        return;
    }

    // COLON, R_BRACE, or other: try expression, then dispatch
    let checkpoint = p.checkpoint();
    super::expression::expression(p);
    p.skip_ws();

    if p.current() == COLON {
        // conditional_with_expr: we already parsed the expression, now wrap it
        p.start_node_at(checkpoint, CONDITIONAL_WITH_EXPR);
        p.bump(); // COLON
        conditional_body(p);
        p.finish_node();
    } else {
        // Bare expression -- wrap it
        p.start_node_at(checkpoint, INNER_EXPRESSION);
        p.finish_node();
    }
}

/// Whether this `{…}` has a `|` of its own, on this line.
fn pipe_ahead(p: &Parser<'_, '_>) -> bool {
    let mut depth = 0u32;
    for i in 0.. {
        match p.nth(i) {
            PIPE if depth == 0 => return true,
            EOF | NEWLINE => return false,
            L_BRACE => depth += 1,
            R_BRACE if depth == 0 => return false,
            R_BRACE => depth -= 1,
            _ => {}
        }
    }
    false
}

/// Parse the body after `expr :` in a conditional.
fn conditional_body(p: &mut Parser<'_, '_>) {
    match p.current() {
        NEWLINE => {
            p.skip_ws();
            if at_multiline_branch_start(p) {
                multiline_branches_cond(p);
            } else {
                branchless_cond_body(p);
            }
        }
        R_BRACE => {
            p.skip_ws();
            inline_branches_cond(p);
        }
        _ => {
            inline_branches_cond(p);
        }
    }
}

// ── Sequence with annotation ────────────────────────────────────────

fn at_sequence_annotation(p: &Parser<'_, '_>) -> bool {
    matches!(p.current(), AMP | BANG | TILDE | DOLLAR) || at_sequence_words(p)
}

/// `once:`, `shuffle once:` and the like. Without the `:` they're ordinary
/// words, as in `{once|twice}`, or names, as in `{cycle > 2: …}`.
fn at_sequence_words(p: &Parser<'_, '_>) -> bool {
    let mut words = 0;
    while is_sequence_word(p.nth_keyword(words)) {
        words += 1;
    }
    words > 0 && p.nth(words) == COLON
}

fn is_sequence_word(kind: SyntaxKind) -> bool {
    matches!(kind, KW_STOPPING | KW_CYCLE | KW_SHUFFLE | KW_ONCE)
}

/// Parse a sequence with annotation.
///
/// ```text
/// sequence_with_annotation = { sequence_annotation ~ (multiline_branches_seq | inline_branches_seq) }
/// ```
fn sequence_with_annotation(p: &mut Parser<'_, '_>) {
    p.start_node(SEQUENCE_WITH_ANNOTATION);

    // Parse annotation
    match p.current() {
        AMP | BANG | TILDE | DOLLAR => {
            p.start_node(SEQUENCE_SYMBOL_ANNOTATION);
            while matches!(p.current(), AMP | BANG | TILDE | DOLLAR) {
                p.bump();
            }
            p.finish_node();
        }
        _ if at_sequence_words(p) => {
            p.start_node(SEQUENCE_WORD_ANNOTATION);
            while is_sequence_word(p.keyword()) {
                p.bump_keyword();
                p.skip_ws();
            }
            p.expect(COLON);
            p.finish_node();
        }
        _ => {
            p.error("expected sequence annotation".into());
        }
    }

    // Branches: multiline or inline. A space before the first inline branch
    // is part of that branch's text, as in ink.
    if p.current() == R_BRACE {
        p.skip_ws();
        p.error("expected sequence branches".into());
    } else if p.current() == NEWLINE {
        p.skip_ws();
        multiline_branches_seq(p);
    } else {
        inline_branches_seq(p);
    }

    p.finish_node();
}

/// Parse inline sequence branches: `content | content | ...`
fn inline_branches_seq(p: &mut Parser<'_, '_>) {
    p.start_node(INLINE_BRANCHES_SEQ);
    branch_content(p);
    while p.current() == PIPE {
        p.skip_ws();
        p.bump(); // PIPE
        branch_content(p);
    }
    p.finish_node();
}

/// Parse multiline sequence branches.
fn multiline_branches_seq(p: &mut Parser<'_, '_>) {
    p.start_node(MULTILINE_BRANCHES_SEQ);
    // Consume leading newlines and whitespace
    while matches!(p.current(), NEWLINE) {
        p.bump();
        p.skip_ws();
    }
    skip_blank_lines(p);

    while at_multiline_branch_start(p) {
        multiline_branch_seq(p);
    }
    p.finish_node();
}

/// Parse a single multiline sequence branch: `- content`.
fn multiline_branch_seq(p: &mut Parser<'_, '_>) {
    p.start_node(MULTILINE_BRANCH_SEQ);
    skip_to_dash(p);
    p.bump(); // MINUS (the dash)
    p.skip_ws();
    multiline_branch_body(p);
    p.finish_node();
}

// ── Conditional ─────────────────────────────────────────────────────

/// Parse `expr : ...` as a standalone `conditional_with_expr`
/// (used in multiline block context).
fn conditional_with_expr_standalone(p: &mut Parser<'_, '_>) {
    p.start_node(CONDITIONAL_WITH_EXPR);
    super::expression::expression(p);
    p.skip_ws();
    if p.current() == COLON {
        p.bump();
        p.skip_ws();
        conditional_body(p);
    } else {
        p.error("expected `:` in conditional".into());
    }
    p.finish_node();
}

/// Parse inline conditional branches: `true_content | false_content?`
fn inline_branches_cond(p: &mut Parser<'_, '_>) {
    p.start_node(INLINE_BRANCHES_COND);
    branch_content(p);
    if p.current() == PIPE {
        p.skip_ws();
        p.bump(); // PIPE
        branch_content(p);
    }
    p.finish_node();
}

/// Parse multiline conditional branches.
fn multiline_branches_cond(p: &mut Parser<'_, '_>) {
    p.start_node(MULTILINE_BRANCHES_COND);
    while matches!(p.current(), NEWLINE) {
        p.bump();
        p.skip_ws();
    }
    skip_blank_lines(p);

    while at_multiline_branch_start(p) {
        multiline_branch_cond(p);
    }
    p.finish_node();
}

/// Parse a multiline conditional: just branches after a NEWLINE.
fn multiline_conditional(p: &mut Parser<'_, '_>) {
    p.start_node(MULTILINE_CONDITIONAL);
    while matches!(p.current(), NEWLINE) {
        p.bump();
        p.skip_ws();
    }
    skip_blank_lines(p);

    while at_multiline_branch_start(p) {
        multiline_branch_cond(p);
    }
    p.finish_node();
}

/// Parse a multiline conditional branch.
///
/// ```text
/// multiline_branch_cond = {
///     NEWLINE? ~ WS* ~ "-" ~ !">" ~ WS*
///   ~ ("else" ~ ":"? | expression ~ ":")? ~ WS*
///   ~ multiline_branch_body
/// }
/// ```
fn multiline_branch_cond(p: &mut Parser<'_, '_>) {
    p.start_node(MULTILINE_BRANCH_COND);
    skip_to_dash(p);
    p.bump(); // MINUS (the dash)
    p.skip_ws();

    // Optional condition: "else" or expression ":"
    if p.current() == KW_ELSE {
        p.bump(); // else
        p.skip_ws();
        if p.current() == COLON {
            p.bump();
        }
        p.skip_ws();
    } else if super::expression::expression_then_colon(p) {
        super::expression::expression(p);
        p.skip_ws();
        p.bump(); // COLON
        p.skip_ws();
    }

    multiline_branch_body(p);
    p.finish_node();
}

/// Parse branchless conditional body (content after `:` with no `-` branch markers).
fn branchless_cond_body(p: &mut Parser<'_, '_>) {
    p.start_node(BRANCHLESS_COND_BODY);

    // Consume the leading NEWLINE and strip indentation
    if p.current() == NEWLINE {
        p.bump();
        p.skip_ws();
    }

    // Track whether we're at the logical start of a line.  MINUS is only
    // a branch/else marker at line start; mid-content MINUS (e.g. `<>-<>`)
    // is literal text.
    let mut at_line_start = true;

    // Content until we hit a branch start, closing brace
    loop {
        match p.current() {
            R_BRACE | EOF => break,
            NEWLINE => {
                // Check if next line starts a branch
                if at_multiline_branch_start(p) {
                    // This is an else branch
                    else_branch(p);
                    break;
                }
                p.bump();
                // Strip leading indentation on the next line so it doesn't
                // leak into text content (inklecate strips it too).
                p.skip_ws();
                at_line_start = true;
            }
            MINUS if at_line_start => {
                // `- else:` branch (the NEWLINE before was consumed by
                // logic_line or skip_ws, so we land here directly).
                else_branch(p);
                break;
            }
            STAR | PLUS if at_line_start => {
                super::choice::choice(p);
                // choice() always consumes its trailing newline, leaving
                // us at the start of the next line — strip indentation.
                p.skip_ws();
                at_line_start = true;
            }
            // A mid-line `#` starts a tag too.
            HASH => {
                p.skip_ws();
                super::tag::tag_line(p, true);
                p.skip_ws();
                at_line_start = true;
            }
            // `TODO: text` (issue #3353) — an author note, only recognized
            // when it starts a line, exactly like `HASH`/tags above.
            // `super::story::author_warning_in_branch` consumes its own
            // trailing newline, same as `tag_line`, so the same post-call
            // `skip_ws` strips the next line's leading indentation. It
            // stops at an unmatched `R_BRACE` too, so `TODO: fix }` on the
            // block's last line doesn't swallow the closing brace (PR
            // #3367 review).
            _ if at_line_start && super::story::at_author_warning(p, true) => {
                super::story::author_warning_in_branch(p);
                p.skip_ws();
                at_line_start = true;
            }
            _ if at_line_start && super::declaration::at_inline_declaration(p) => {
                super::declaration::declaration(p);
                p.skip_ws();
                at_line_start = true;
            }
            TILDE if at_line_start => {
                p.skip_ws();
                super::logic::logic_line(p, true);
                // Logic lines may consume their trailing newline, leaving
                // us at the start of the next line — strip indentation.
                p.skip_ws();
                at_line_start = true;
            }
            L_BRACE => {
                inline_logic(p);
                at_line_start = false;
            }
            DIVERT | TUNNEL_ONWARDS | THREAD => {
                p.skip_ws();
                super::divert::divert(p);
                at_line_start = false;
            }
            GLUE => {
                p.skip_ws();
                p.start_node(GLUE_NODE);
                p.bump();
                p.finish_node();
                at_line_start = false;
            }
            BACKSLASH => {
                if matches!(p.nth_raw(1), NEWLINE | EOF) {
                    p.start_node(TEXT);
                    p.bump();
                    p.finish_node();
                } else {
                    p.skip_ws(); // flush trivia before the `\`
                    p.start_node(ESCAPE);
                    p.bump(); // backslash
                    p.bump_text(); // escaped char
                    p.finish_node();
                }
                at_line_start = false;
            }
            _ => {
                let before = p.pos();
                multiline_branch_text(p);
                if p.pos() == before {
                    // Zero progress: the raw position sits on a mid-line
                    // comment (`BLOCK_COMMENT`/`LINE_COMMENT`), the only
                    // trivia kind `multiline_branch_text` stops on -- every
                    // other stop-list token has its own arm above.
                    // Mirrors `branch_content`'s catch-all
                    // (#2366/#2958/#2960/#2974): elide the comment and
                    // retry; if `skip_comment_tokens` is a no-op, the
                    // position truly cannot move and we must break.
                    p.skip_comment_tokens();
                    if p.pos() == before {
                        break;
                    }
                }
                at_line_start = false;
            }
        }
    }

    p.finish_node();
}

/// Parse an else branch at the end of a branchless conditional body.
fn else_branch(p: &mut Parser<'_, '_>) {
    p.start_node(ELSE_BRANCH);
    multiline_branch_cond(p);
    p.finish_node();
}

// ── Shared branch helpers ───────────────────────────────────────────

/// Returns `true` if we're at a multiline branch start.
/// Peeks past optional NEWLINE and whitespace to check for `-` not followed by `>`.
fn at_multiline_branch_start(p: &Parser<'_, '_>) -> bool {
    let mut i = 0;
    loop {
        match p.nth(i) {
            NEWLINE => {
                i += 1;
            }
            MINUS => return true,
            _ => return false,
        }
    }
}

/// Skip what [`at_multiline_branch_start`] looked past. The body parser breaks
/// on the NEWLINE before the next branch, so that can be several lines, with
/// comments on them.
fn skip_to_dash(p: &mut Parser<'_, '_>) {
    while p.nth_raw(0) == NEWLINE || p.nth_raw(0).is_trivia() {
        p.bump();
    }
}

/// Parse a multiline branch body.
///
/// ```text
/// multiline_branch_body = { (multiline_branch_body_item | body_newline)* }
/// ```
///
/// NOTE: Gathers (`-`) inside inner blocks are forbidden by the ink spec
/// but we don't yet emit a diagnostic for them — the MINUS arm just breaks
/// out of the body loop (same as a branch separator).
fn multiline_branch_body(p: &mut Parser<'_, '_>) {
    p.start_node(MULTILINE_BRANCH_BODY);
    // Track whether we're at the logical start of a line, mirroring
    // `branchless_cond_body`'s `at_line_start`. Only there does a `-`, `*`,
    // `+`, `~` or `TODO` mean something; after a `{…}`, it's text (#3788).
    let mut at_line_start = true;
    loop {
        // Strip leading indentation at the start of each line so it doesn't
        // leak into text content (inklecate strips it at parse time too).
        // This runs on every iteration because sub-parsers (choice, logic_line)
        // may consume their trailing NEWLINE, leaving us at the start of a
        // new indented line without the NEWLINE handler below firing.
        p.skip_ws();
        match p.current() {
            EOF | R_BRACE => break,
            MINUS if at_line_start => break,
            NEWLINE => {
                // body_newline: NEWLINE not followed by branch start
                if next_line_is_branch(p) {
                    break;
                }
                p.bump();
                at_line_start = true;
            }
            STAR | PLUS if at_line_start => {
                // Choices participate in the outer weave structure.
                // `choice()` always consumes its trailing newline, leaving
                // us at the start of the next line.
                super::choice::choice(p);
                at_line_start = true;
            }
            HASH => {
                // A mid-line `#` genuinely starts a tag in ink (unlike
                // `TODO` below), so this arm stays ungated. `tag_line`
                // consumes its trailing newline.
                super::tag::tag_line(p, true);
                at_line_start = true;
            }
            // `TODO: text` (issue #3353) — same author-note recognition as
            // `HASH` above, shared with `branchless_cond_body` via
            // `super::story::author_warning_in_branch`. Gated on
            // `at_line_start`: a mid-line `TODO` word is ordinary prose (it
            // is NOT already absorbed into `TEXT` by `multiline_branch_text`
            // on its own — `multiline_branch_text` doesn't stop on
            // `KW_TODO` — so without this guard the arm fires mid-sentence
            // too; the guard, not the text scanner, is what keeps it out).
            _ if at_line_start && super::story::at_author_warning(p, true) => {
                super::story::author_warning_in_branch(p);
                at_line_start = true;
            }
            _ if at_line_start && super::declaration::at_inline_declaration(p) => {
                super::declaration::declaration(p);
                at_line_start = true;
            }
            TILDE if at_line_start => {
                p.skip_ws();
                super::logic::logic_line(p, true);
                at_line_start = true;
            }
            L_BRACE => {
                inline_logic(p);
                at_line_start = false;
            }
            GLUE => {
                p.skip_ws();
                p.start_node(GLUE_NODE);
                p.bump();
                p.finish_node();
                at_line_start = false;
            }
            BACKSLASH => {
                if matches!(p.nth_raw(1), NEWLINE | EOF) {
                    // Backslash before newline/EOF — consume as text to avoid stall
                    p.start_node(TEXT);
                    p.bump();
                    p.finish_node();
                } else {
                    p.skip_ws(); // flush trivia before the `\`
                    p.start_node(ESCAPE);
                    p.bump(); // backslash
                    p.bump_text(); // escaped char
                    p.finish_node();
                }
                at_line_start = false;
            }
            DIVERT | TUNNEL_ONWARDS | THREAD => {
                super::divert::divert(p);
                at_line_start = false;
            }
            _ => {
                let before = p.pos();
                multiline_branch_text(p);
                if p.pos() == before {
                    // Unlike `branchless_cond_body`'s and `branch_content`'s
                    // catch-alls, this retry is unreachable today: this
                    // loop's very first statement on every iteration is the
                    // unconditional `p.skip_ws()` above, and comment tokens
                    // are trivia (`SyntaxKind::is_trivia` covers
                    // `LINE_COMMENT`/`BLOCK_COMMENT`), so a mid-line comment
                    // is already consumed by `skip_ws()` before control ever
                    // reaches `multiline_branch_text` -- confirmed by
                    // instrumenting this arm and `branchless_cond_body`'s
                    // sibling retry: `branchless_cond_body` hit its retry 3
                    // times running the full suite, this arm hit it 0 times.
                    // No other non-trivia token can land here with zero
                    // progress either (every other stop-list token, and
                    // `MINUS`, already has its own arm above). Kept only as
                    // a defensive guard against a future change to the
                    // trivia-skipping order above; `skip_comment_tokens`
                    // stays a safe no-op if that invariant ever breaks.
                    p.skip_comment_tokens();
                    if p.pos() == before {
                        break;
                    }
                }
                at_line_start = false;
            }
        }
    }
    p.finish_node();
}

/// Check if the line after the current NEWLINE starts a branch (WS* - !>).
fn next_line_is_branch(p: &Parser<'_, '_>) -> bool {
    let mut offset = 1; // skip past the NEWLINE
    loop {
        match p.nth(offset) {
            NEWLINE => offset += 1,
            MINUS => return true,
            _ => return false,
        }
    }
}

/// Parse multiline branch text.
fn multiline_branch_text(p: &mut Parser<'_, '_>) {
    p.start_node(TEXT);
    loop {
        if p.at_eof() {
            break;
        }
        match p.nth_raw(0) {
            NEWLINE | L_BRACE | R_BRACE | GLUE | DIVERT | TUNNEL_ONWARDS | LINE_COMMENT
            | BLOCK_COMMENT | BACKSLASH | EOF | THREAD | HASH => break,
            _ => p.bump_text(),
        }
    }
    p.finish_node();
}

// ── Shared inline branch content ────────────────────────────────────

/// Parse branch content (inline): text, `inline_logic`, glue, escapes until `|` or `}`.
fn branch_content(p: &mut Parser<'_, '_>) {
    p.start_node(BRANCH_CONTENT);
    // Whether anything has been parsed in this branch yet: a branch with
    // only whitespace in it stays empty.
    let mut started = false;
    loop {
        p.skip_comments_before_space();
        let at = p.current();
        match at {
            // Whitespace after the branch's last construct, before its
            // `|` or `}` (#2982): text too (`{ {a} | c}.` prints `A .` in
            // ink). After plain text there is none left over: `branch_text`
            // already took it.
            PIPE | R_BRACE if started && p.nth_raw(0) == WHITESPACE => {
                branch_text(p);
                break;
            }
            PIPE | R_BRACE | NEWLINE | EOF => break,
            HASH if super::tag::space_before_tags_is_text(p) => branch_text(p),
            // The rest of the branch belongs to the tags, up to a divert.
            HASH => super::tag::tags(p, &[PIPE, R_BRACE]),
            // Whitespace (or a comment) before a `{`, at the start of the
            // branch (#3782) or after earlier content (#2982): keep it as TEXT, the way `content::mixed_content`'s
            // `L_BRACE` arm does, then let the loop come back for the `{`.
            // Every path here advances: `branch_text` takes the
            // whitespace, `skip_comment_tokens` a comment it stopped at.
            L_BRACE if p.nth_raw(0) != L_BRACE => {
                let before = p.pos();
                branch_text(p);
                if p.pos() == before {
                    p.skip_comment_tokens();
                }
                if p.pos() == before {
                    p.skip_ws();
                    inline_logic(p);
                }
            }
            L_BRACE => {
                p.skip_ws();
                inline_logic(p);
            }
            // A space before these is text too, as on a line (#3810).
            GLUE | DIVERT | TUNNEL_ONWARDS | THREAD if p.nth_raw(0) == WHITESPACE => {
                branch_text(p);
            }
            GLUE => {
                p.skip_ws();
                p.start_node(GLUE_NODE);
                p.bump();
                p.finish_node();
            }
            DIVERT | TUNNEL_ONWARDS | THREAD => {
                p.skip_ws();
                super::divert::divert(p);
            }
            // A `~` logic statement at the start of an inline branch is invalid
            // ink — logic only lives in a multiline conditional block. (A literal
            // mid-text tilde is consumed inside `branch_text`, so it never reaches
            // here.) Reject it with a diagnostic and recover.
            TILDE => {
                p.error_recover(
                    "logic statements aren't allowed in an inline conditional; \
                     use a multiline block, e.g. `{ cond:` then `~ ...` on its own line",
                );
            }
            // As for `{`: a space before the escape is text, which the
            // catch-all arm takes first.
            BACKSLASH if p.nth_raw(0) == BACKSLASH => {
                if matches!(p.nth_raw(1), NEWLINE | EOF) {
                    // Backslash before newline/EOF — consume as text to avoid stall
                    p.start_node(TEXT);
                    p.bump();
                    p.finish_node();
                } else {
                    p.start_node(ESCAPE);
                    p.bump(); // backslash
                    p.bump_text(); // escaped char
                    p.finish_node();
                }
            }
            _ => {
                let before = p.pos();
                branch_text(p);
                if p.pos() == before {
                    // Zero progress has two possible causes here (mirrors
                    // `content::mixed_content`'s and
                    // `choice::choice_content_elements`'s catch-all arms,
                    // #2366/#2958, #2960/#2974):
                    //
                    //  1. The raw position sits on a mid-line comment
                    //     (`BLOCK_COMMENT`/`LINE_COMMENT`) -- the only
                    //     trivia kind `branch_text` treats as a stop
                    //     token. Eliding it (comment tokens only, not
                    //     surrounding whitespace -- see
                    //     `skip_comment_tokens`) always advances
                    //     `p.pos()`, so retry via the outer loop on the
                    //     next iteration.
                    //  2. The raw position sits on a genuine non-trivia
                    //     stop token with no other arm to claim it (e.g. a
                    //     stray `#` at line start already claimed by the
                    //     `HASH` arm above, so in practice this is a
                    //     defensive break for any future stop-list
                    //     addition). `skip_comment_tokens` is a no-op
                    //     here, so the position truly cannot move and we
                    //     must break to avoid looping forever.
                    p.skip_comment_tokens();
                    if p.pos() == before {
                        break;
                    }
                }
            }
        }
        started = true;
    }
    p.finish_node();
}

/// Parse a run of branch text characters.
fn branch_text(p: &mut Parser<'_, '_>) {
    p.start_node(TEXT);
    loop {
        if p.at_eof() {
            break;
        }
        match p.nth_raw(0) {
            PIPE | L_BRACE | R_BRACE | GLUE | DIVERT | TUNNEL_ONWARDS | LINE_COMMENT
            | BLOCK_COMMENT | NEWLINE | BACKSLASH | EOF | THREAD | HASH => break,
            _ => p.bump_text(),
        }
    }
    p.finish_node();
}

// ── Helpers ─────────────────────────────────────────────────────────

fn skip_blank_lines(p: &mut Parser<'_, '_>) {
    while p.current() == NEWLINE {
        p.bump();
        p.skip_ws();
    }
}
