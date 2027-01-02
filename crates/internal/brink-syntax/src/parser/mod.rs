mod choice;
mod content;
mod declaration;
mod divert;
mod expression;
mod gather;
mod inline;
mod knot;
mod logic;
mod story;
mod tag;
mod types;

use std::collections::HashMap;

use crate::SyntaxKind::{
    self, BLOCK_COMMENT, COLON, COMMA, EOF, EQ, EQ_EQ, ERROR, FLOAT, IDENT, INTEGER, KW_AND,
    KW_CYCLE, KW_DONE, KW_END, KW_EXTERNAL, KW_FALSE, KW_HAS, KW_HASNT, KW_IMPORT, KW_INCLUDE,
    KW_MOD, KW_ONCE, KW_OR, KW_REF, KW_SHUFFLE, KW_STOPPING, KW_TODO, KW_TRUE, L_BRACE, L_PAREN,
    LINE_COMMENT, NEWLINE, PIPE, QUOTE, R_BRACE, R_PAREN,
};
// `IDENT` above is also used by `at_kw_text`/`nth_text` (soft-keyword lookup).
use crate::lexer::{self, Mode};
use rowan::GreenNode;

/// Result of parsing an Ink source file.
///
/// `PartialEq` compares the green tree structurally (rowan `GreenNode`
/// equality is content-based) plus the error list — used by the salsa
/// `parse` query in `brink-db` for early-cutoff backdating.
#[derive(Clone, PartialEq, Eq)]
pub struct Parse {
    green: GreenNode,
    errors: Vec<ParseError>,
}

impl Parse {
    /// The root green node of the lossless CST.
    #[must_use]
    pub fn green(&self) -> &GreenNode {
        &self.green
    }

    /// The root syntax node (typed wrapper around the green tree).
    #[must_use]
    pub fn syntax(&self) -> crate::SyntaxNode {
        crate::SyntaxNode::new_root(self.green.clone())
    }

    /// Parse errors encountered.
    #[must_use]
    pub fn errors(&self) -> &[ParseError] {
        &self.errors
    }
}

/// A parse error with a message and the source range it points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    /// Byte range in the source that the error points at.
    pub range: rowan::TextRange,
}

/// Parse an Ink source string into a lossless CST.
#[must_use]
pub fn parse(source: &str) -> Parse {
    let mut p = Parser::new(source);
    story::source_file(&mut p);
    let green = p.builder.finish();
    Parse {
        green,
        errors: p.errors,
    }
}

/// Parse with a shared [`rowan::NodeCache`] for green-node interning.
///
/// Re-parsing the same source through the same cache produces structurally
/// identical subtrees that share the same `Arc` allocation, enabling O(1)
/// pointer-equality checks via `GreenNode::eq`.
pub fn parse_with_cache(source: &str, cache: &mut rowan::NodeCache) -> Parse {
    let mut p = Parser::with_cache(source, cache);
    story::source_file(&mut p);
    let green = p.builder.finish();
    Parse {
        green,
        errors: p.errors,
    }
}

// ── Parser internals ────────────────────────────────────────────────

/// Maximum nesting depth for recursive grammar rules (inline logic, expressions,
/// parenthesized groups). Prevents stack overflow and superlinear parse time on
/// pathological input. 256 matches Rust's default `recursion_limit`.
const MAX_DEPTH: u32 = 256;

/// How many times over a file may be lexed again in total, see
/// [`Parser::bump_text`]. Ordinary text needs one or two.
const RELEX_BUDGET_FACTOR: usize = 32;

/// The parser. Holds the tokens still to be parsed and a `GreenNodeBuilder`.
pub(crate) struct Parser<'t, 'c> {
    source: &'t str,
    /// The tokens still to be parsed, **last first**: the current one is at
    /// the end. Lexing part of a line again ([`Parser::bump_text`]) replaces
    /// the nearest ones, which this way costs nothing for the rest of the
    /// file. An index into it doesn't change when tokens after it are taken.
    tokens: Vec<Token<'t>>,
    /// The indices in `tokens` that aren't trivia, so `nth(n)` is O(1).
    non_trivia: Vec<usize>,
    /// The indices in `tokens` of each `==` and `=` that starts the header of
    /// a knot or a stitch.
    headers: Vec<usize>,
    /// Whether the next header and all after it is hidden, see
    /// [`Parser::up_to_header`].
    hide_next_header: bool,
    /// Tokens before this index in `tokens` are hidden.
    end: usize,
    /// Byte offset of the current token.
    offset: usize,
    /// How many tokens were taken so far.
    pos: usize,
    /// The lexer's mode at the current token.
    mode: Mode,
    /// How many more bytes may be lexed again, see [`Parser::bump_text`].
    relex_budget: usize,
    depth: u32,
    /// What [`Parser::try_ahead`] found, by offset.
    tried: HashMap<usize, bool>,
    builder: rowan::GreenNodeBuilder<'c>,
    errors: Vec<ParseError>,
}

#[derive(Clone, Copy)]
struct Token<'t> {
    /// What the parser sees. `IDENT` for a [contextual keyword](is_contextual).
    kind: SyntaxKind,
    /// What the lexer found, so a keyword is always that here.
    lexed: SyntaxKind,
    text: &'t str,
    /// What's in the `{…}` that an `L_BRACE` starts.
    /// See [`build_brace_scan`](Parser::build_brace_scan).
    brace_scan: BraceScan,
}

/// What a `{…}` has of its own, not in another `{…}` inside it, up to the end
/// of the line it is on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct BraceScan {
    /// `PIPE`, `COLON`, or `EOF` for neither.
    delimiter: SyntaxKind,
    /// Whether it has a `|`, also if `delimiter` is `COLON`.
    has_pipe: bool,
}

impl BraceScan {
    const NOTHING: Self = Self {
        delimiter: EOF,
        has_pipe: false,
    };
}

/// Whether this token can be the name of a knot or a stitch.
fn is_name(kind: SyntaxKind) -> bool {
    kind == IDENT || kind.is_keyword()
}

/// Whether a single `=` at the start of a line opens a stitch, when `next`
/// comes after it. `= 3` is text. So is a lone `=` in ink, but that's more
/// likely a stitch without a name yet, so here it's an error.
pub(crate) fn starts_stitch(next: SyntaxKind) -> bool {
    is_name(next) || matches!(next, NEWLINE | EOF)
}

/// The keywords that ink only reads as such in one place, and that are names
/// like any other elsewhere: `VAR cycle = 3`, `{once|twice}`, `{and and or}`.
///
/// To the parser they're an `IDENT`. Where one can be a keyword, the parser
/// asks for it with [`Parser::keyword`] and takes it with
/// [`Parser::bump_keyword`], so the tree has the keyword's own kind only where
/// it is one.
pub(crate) fn is_contextual(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        KW_AND
            | KW_OR
            | KW_MOD
            | KW_HAS
            | KW_HASNT
            | KW_ONCE
            | KW_CYCLE
            | KW_SHUFFLE
            | KW_STOPPING
            | KW_DONE
            | KW_END
            | KW_REF
            | KW_TODO
            | KW_INCLUDE
            | KW_EXTERNAL
            | KW_IMPORT
    )
}

impl<'t> Parser<'t, 'static> {
    fn new(source: &'t str) -> Self {
        Self::with_builder(source, rowan::GreenNodeBuilder::new())
    }
}

impl<'t, 'c> Parser<'t, 'c> {
    fn with_cache(source: &'t str, cache: &'c mut rowan::NodeCache) -> Self {
        Self::with_builder(source, rowan::GreenNodeBuilder::with_cache(cache))
    }

    fn with_builder(source: &'t str, builder: rowan::GreenNodeBuilder<'c>) -> Self {
        let mut parser = Self {
            source,
            tokens: Vec::new(),
            non_trivia: Vec::new(),
            headers: Vec::new(),
            hide_next_header: false,
            end: 0,
            offset: 0,
            pos: 0,
            mode: Mode::default(),
            relex_budget: source.len().saturating_mul(RELEX_BUDGET_FACTOR),
            depth: 0,
            tried: HashMap::new(),
            builder,
            errors: Vec::new(),
        };
        parser.push_front(&lexer::lex(source));
        parser
    }

    /// Put `tokens` before the ones still to be parsed.
    fn push_front(&mut self, tokens: &[(SyntaxKind, &'t str)]) {
        let brace_scan = Self::build_brace_scan(tokens);
        let old = self.tokens.len();
        self.tokens.reserve(tokens.len());
        for (&(kind, text), &brace_scan) in tokens.iter().zip(&brace_scan).rev() {
            if !kind.is_trivia() {
                self.non_trivia.push(self.tokens.len());
            }
            self.tokens.push(Token {
                kind: if is_contextual(kind) { IDENT } else { kind },
                lexed: kind,
                text,
                brace_scan,
            });
        }
        self.find_headers(old);
    }

    /// Find the headers in `tokens` from the index `first` on.
    fn find_headers(&mut self, first: usize) {
        // The one before it is next to a token that changed.
        let start = self.non_trivia.partition_point(|&i| i < first);
        let start = start.saturating_sub(1);
        let changed = self.non_trivia.get(start).copied().unwrap_or(first);
        while self.headers.last().is_some_and(|&header| header >= changed) {
            self.headers.pop();
        }
        let kind = |i: usize| {
            let token = self.non_trivia.get(i).and_then(|&i| self.tokens.get(i));
            token.map_or(EOF, |token| token.kind)
        };
        for i in start..self.non_trivia.len() {
            let is_header = match kind(i) {
                EQ_EQ => true,
                EQ => starts_stitch(i.checked_sub(1).map_or(EOF, kind)),
                _ => false,
            };
            let starts_file = i + 1 == self.non_trivia.len() && self.offset == 0;
            if is_header && (starts_file || kind(i + 1) == NEWLINE) {
                self.headers.push(self.non_trivia[i]);
            }
        }
        self.hide_header();
    }

    /// Whether the current token starts a header. A `==` further on in a line
    /// doesn't, even if what came before it ended early.
    fn at_header(&self) -> bool {
        let next = self
            .headers
            .iter()
            .rev()
            .find(|&&it| it < self.tokens.len());
        next.is_some() && next == self.non_trivia.last()
    }

    /// Whether the current token, after the dash of a gather or a branch, reads
    /// as a header.
    fn reads_as_header(&self) -> bool {
        match self.current() {
            EQ_EQ => true,
            EQ => is_name(self.nth(1)),
            _ => false,
        }
    }

    /// Start a header at the current token.
    fn start_header(&mut self) {
        self.headers.extend(self.non_trivia.last());
    }

    fn hide_header(&mut self) {
        while self
            .headers
            .last()
            .is_some_and(|&header| header >= self.tokens.len())
        {
            self.headers.pop();
        }
        let header = self.headers.last().filter(|_| self.hide_next_header);
        self.end = header.map_or(0, |header| header + 1);
    }

    /// Parse something that can't have the header of a knot or a stitch in it,
    /// such as a line. It sees the end of the file where the next one starts,
    /// so that a missing `}` or `)` doesn't take in the rest of the file
    /// (#3942).
    fn up_to_header(&mut self, rule: impl FnOnce(&mut Self)) {
        self.hide_next_header = true;
        self.hide_header();
        rule(self);
        self.hide_next_header = false;
        self.end = 0;
    }

    /// Remove the current token, unless it's hidden.
    fn pop_front(&mut self) -> Option<Token<'t>> {
        if self.at_eof() {
            return None;
        }
        self.pop_any()
    }

    /// Remove the current token.
    fn pop_any(&mut self) -> Option<Token<'t>> {
        let token = self.tokens.pop()?;
        if self.non_trivia.last() == Some(&self.tokens.len()) {
            self.non_trivia.pop();
        }
        Some(token)
    }

    /// O(n) pre-pass: for each `L_BRACE`, classify the brace pair as `COLON`
    /// (conditional), `PIPE` (sequence), or `EOF` (bare expression).
    ///
    /// Classification rules (`||`-aware):
    ///  1. If a **single** `|` (not part of `||`) appears at depth-0 →
    ///     sequence (`PIPE`), regardless of any COLON.
    ///  2. Else if `COLON` appears at depth-0 → conditional (`COLON`).
    ///  3. Else if `||` appears (no single `|`, no COLON) → sequence (`PIPE`),
    ///     since `||` without a conditional colon means two separators.
    ///  4. Neither → bare expression (`EOF`).
    ///
    /// A line goes on after a block in it that takes several, so the `|` in
    ///
    /// ```text
    /// {a {stopping:
    ///   - b
    ///   } | c}
    /// ```
    ///
    /// is on the same line as the first `{` (#3933).
    ///
    /// Examples:
    ///  - `{a|b:c}` — single `|` → sequence (rule 1)
    ///  - `{x || y: body}` — no single `|`, has COLON → conditional (rule 2)
    ///  - `{a||b}` — `||` only, no COLON → sequence (rule 3)
    ///  - `{x}` — neither → bare expression (rule 4)
    fn build_brace_scan(tokens: &[(SyntaxKind, &str)]) -> Vec<BraceScan> {
        // Stack entries track what we've seen at depth-0 inside each brace pair.
        // `single_pipe_before_colon` is the key signal: a lone `|` that appears
        // before any `:` means this brace pair is a sequence, not a conditional
        // (the `|` is a separator, not part of a conditional body like `{x: a|b}`).
        struct Entry {
            brace_pos: usize,
            has_colon: bool,
            has_pipe: bool,
            single_pipe_before_colon: bool,
        }

        fn classify(e: &Entry) -> BraceScan {
            let delimiter = if e.single_pipe_before_colon {
                PIPE // rule 1: single `|` before `:` → sequence
            } else if e.has_colon {
                COLON // rule 2: colon (with only `||` or no pipe before it) → conditional
            } else if e.has_pipe {
                PIPE // rule 3: `||` without colon → sequence separators
            } else {
                EOF // rule 4: bare expression
            };
            BraceScan {
                delimiter,
                has_pipe: e.has_pipe,
            }
        }

        let n = tokens.len();
        let mut result = vec![BraceScan::NOTHING; n];

        // Precompute: for each token position, the next non-trivia token index.
        let next_nt = {
            let mut v = vec![n; n];
            let mut last = n;
            for i in (0..n).rev() {
                v[i] = last;
                if !tokens[i].0.is_trivia() {
                    last = i;
                }
            }
            v
        };

        // `None` for a brace pair whose line has ended.
        let mut stack: Vec<Option<Entry>> = Vec::new();
        let mut prev_nt = EOF;

        for (i, &(kind, _)) in tokens.iter().enumerate() {
            if kind.is_trivia() {
                continue;
            }
            match kind {
                L_BRACE => {
                    stack.push(Some(Entry {
                        brace_pos: i,
                        has_colon: false,
                        has_pipe: false,
                        single_pipe_before_colon: false,
                    }));
                    prev_nt = L_BRACE;
                }
                R_BRACE => {
                    if let Some(Some(entry)) = stack.pop() {
                        result[entry.brace_pos] = classify(&entry);
                    }
                    prev_nt = R_BRACE;
                }
                COLON => {
                    if let Some(Some(e)) = stack.last_mut() {
                        e.has_colon = true;
                    }
                    prev_nt = COLON;
                }
                PIPE => {
                    if let Some(Some(e)) = stack.last_mut() {
                        e.has_pipe = true;
                        // Determine if this is a single `|` (not part of `||`).
                        let next_is_pipe = next_nt[i] < n && tokens[next_nt[i]].0 == PIPE;
                        let prev_is_pipe = prev_nt == PIPE;
                        let is_single = !next_is_pipe && !prev_is_pipe;
                        // Only matters if we haven't seen COLON yet.
                        if is_single && !e.has_colon {
                            e.single_pipe_before_colon = true;
                        }
                    }
                    prev_nt = PIPE;
                }
                NEWLINE => {
                    // Only for the innermost `{`: the line the others are on
                    // goes on after its `}`.
                    if let Some(entry) = stack.last_mut().and_then(Option::take) {
                        result[entry.brace_pos] = classify(&entry);
                    }
                    prev_nt = NEWLINE;
                }
                _ => {
                    prev_nt = kind;
                }
            }
        }

        for entry in stack.into_iter().flatten() {
            result[entry.brace_pos] = classify(&entry);
        }

        result
    }

    /// Returns `true` if the nesting depth limit has been reached.
    fn at_depth_limit(&self) -> bool {
        self.depth >= MAX_DEPTH
    }

    /// What's in the `{…}` that starts at the current raw token.
    fn brace_scan(&self) -> BraceScan {
        self.tokens
            .last()
            .map_or(BraceScan::NOTHING, |token| token.brace_scan)
    }

    // ── Lookahead ───────────────────────────────────────────────

    /// The kind of the current token (or `EOF` if past the end).
    fn current(&self) -> SyntaxKind {
        self.nth(0)
    }

    /// Lookahead by `n` tokens, skipping trivia (WHITESPACE, comments).
    /// `nth(0)` returns the current non-trivia token.
    fn nth(&self, n: usize) -> SyntaxKind {
        self.nth_token(n).map_or(EOF, |token| token.kind)
    }

    /// The current token as the keyword it may be. Like [`current`](Self::current),
    /// but a [contextual keyword](is_contextual) isn't an `IDENT` here.
    fn keyword(&self) -> SyntaxKind {
        self.nth_keyword(0)
    }

    /// [`keyword`](Self::keyword) for the `n`-th token ahead.
    fn nth_keyword(&self, n: usize) -> SyntaxKind {
        self.nth_token(n).map_or(EOF, |token| token.lexed)
    }

    fn nth_token(&self, n: usize) -> Option<&Token<'t>> {
        let index = self.non_trivia.len().checked_sub(n + 1)?;
        let index = self.non_trivia[index];
        self.tokens.get(index).filter(|_| index >= self.end)
    }

    /// Lookahead by `n` tokens WITHOUT skipping trivia.
    fn nth_raw(&self, n: usize) -> SyntaxKind {
        self.tokens
            .len()
            .checked_sub(n + 1)
            .filter(|&index| index >= self.end)
            .map_or(EOF, |index| self.tokens[index].kind)
    }

    /// The source text of the `n`-th non-trivia token ahead (skipping
    /// trivia), or `""` past end-of-file. Used to recognize T1b's
    /// contextual block keywords (`if`, `while`, `for`, `in`, `break`,
    /// `continue`) without reserving them globally — they stay plain
    /// `IDENT` tokens everywhere outside a `~ { … }` block, so existing ink
    /// content using those words as identifiers is byte-for-byte unaffected.
    fn nth_text(&self, n: usize) -> &'t str {
        self.nth_token(n).map_or("", |token| token.text)
    }

    /// Returns `true` if the current token is `IDENT` with exactly this text
    /// — a contextual (soft) keyword check. See [`Parser::nth_text`].
    fn at_kw_text(&self, text: &str) -> bool {
        self.current() == IDENT && self.nth_text(0) == text
    }

    /// Returns `true` if the current non-trivia token matches `kind`.
    fn at(&self, kind: SyntaxKind) -> bool {
        self.current() == kind
    }

    /// Returns `true` if we're at end-of-file.
    fn at_eof(&self) -> bool {
        self.tokens.len() <= self.end
    }

    /// The tokens still to be parsed, in order, without the hidden ones.
    fn rest(&self) -> impl Iterator<Item = &Token<'t>> {
        self.tokens.iter().skip(self.end).rev()
    }

    /// Current position in the token stream (for loop-progress checks).
    fn pos(&self) -> usize {
        self.pos
    }

    /// Try `rule` on what is left of this line without taking any tokens.
    /// `(…)` and `{…}` may span lines. `false` if there is no `:` outside of
    /// them, which is what `rule` is there to find.
    ///
    /// A trial can come upon a place that needs one itself, in the `{…}` of
    /// a string. Every place keeps its answer, or each level of these would
    /// double the work.
    fn try_ahead(&mut self, rule: impl FnOnce(&mut Parser<'t, 'static>) -> bool) -> bool {
        if let Some(&answer) = self.tried.get(&self.offset) {
            return answer;
        }
        let mut has_colon = false;
        let mut depth = 0u32;
        let mut len = 0;
        for token in self.rest() {
            match token.kind {
                NEWLINE | R_BRACE if depth == 0 => break,
                COLON if depth == 0 => has_colon = true,
                L_BRACE | L_PAREN => depth += 1,
                R_BRACE | R_PAREN => depth = depth.saturating_sub(1),
                _ => {}
            }
            len += 1;
        }
        let answer = has_colon && {
            let tokens = self.tokens[self.tokens.len() - len..].to_vec();
            let non_trivia = (0..len).filter(|&i| !tokens[i].kind.is_trivia()).collect();
            let mut ahead = Parser {
                source: self.source,
                tokens,
                non_trivia,
                headers: Vec::new(),
                hide_next_header: false,
                end: 0,
                offset: self.offset,
                pos: self.pos,
                mode: self.mode.clone(),
                relex_budget: 0,
                depth: self.depth,
                tried: std::mem::take(&mut self.tried),
                builder: rowan::GreenNodeBuilder::new(),
                errors: Vec::new(),
            };
            let answer = rule(&mut ahead);
            self.tried = ahead.tried;
            answer
        };
        self.tried.insert(self.offset, answer);
        answer
    }

    // ── Consumption ─────────────────────────────────────────────

    /// Emit the current token to the builder and advance.
    fn bump(&mut self) {
        if let Some(token) = self.pop_front() {
            self.mode.advance(token.kind);
            self.emit(token);
        }
    }

    /// [`bump`](Self::bump) a token that is a keyword here.
    fn bump_keyword(&mut self) {
        if let Some(mut token) = self.pop_front() {
            self.mode.advance(token.kind);
            token.kind = token.lexed;
            self.emit(token);
        }
    }

    fn emit(&mut self, token: Token<'t>) {
        self.builder
            .token(rowan::SyntaxKind(token.kind as u16), token.text);
        self.offset += token.text.len();
        self.pos += 1;
    }

    /// [`bump`](Self::bump) in a run of text, where a `"` is an ordinary
    /// character (#3783).
    ///
    /// The lexer took it to open a string, so what follows was lexed as
    /// string content: a divert, tag, comment or escape in it isn't there.
    /// So lex it again, as text.
    ///
    /// Every further `"` on the line is then known to be text, so a line is
    /// lexed again once for each level of `{…}` it has text in. The budget
    /// is only for input made to defeat that; past it, a `"` is left as the
    /// lexer had it.
    fn bump_text(&mut self) {
        let opens_string = self.nth_raw(0) == QUOTE && self.mode.quote_opens_string();
        if !opens_string || self.relex_budget == 0 {
            self.bump();
            return;
        }
        let Some(quote) = self.pop_front() else {
            return;
        };
        self.emit(quote);
        let mut in_string = self.mode.clone();
        in_string.advance(QUOTE);
        self.relex_as_text(in_string);
    }

    /// Replace the next tokens, which were lexed starting in `old_mode`, with
    /// the same source lexed as text. That goes on until both give the same
    /// tokens, which is normally the end of the line.
    fn relex_as_text(&mut self, mut old_mode: Mode) {
        self.mode.enter_text();
        let mut old_pos = self.offset;
        let mut new = lexer::relex(self.source, self.offset, self.mode.clone());
        while new.pos() != old_pos || (*new.mode() != old_mode && old_pos < self.source.len()) {
            if new.pos() <= old_pos {
                new.step();
            } else if let Some(token) = self.pop_any() {
                old_pos += token.text.len();
                old_mode.advance(token.kind);
            }
        }
        self.relex_budget = self.relex_budget.saturating_sub(old_pos - self.offset);
        self.push_front(&new.into_tokens());
    }

    /// Just after a `{` that seems to hold an expression: if it has a `"`
    /// where no string can be, it's text after all, and may be a sequence
    /// whose `|` the lexer took for string content, as in
    /// `{She said "hi|bye"}`. Then lex it again as text.
    ///
    /// Returns whether it is one.
    fn relex_as_sequence(&mut self) -> bool {
        if self.relex_budget == 0 || !self.quote_cannot_be_string() {
            return false;
        }
        let mut as_text = self.mode.clone();
        as_text.enter_text();
        let mut lexer = lexer::relex(self.source, self.offset, as_text);
        // The scan has no more use for the `{` than to start a pair.
        let mut tokens = vec![(L_BRACE, "{")];
        let mut open = 1u32;
        while open > 0 && lexer.pos() < self.source.len() {
            lexer.step();
            let Some(&token) = lexer.last() else { break };
            match token.0 {
                NEWLINE => break,
                L_BRACE => open += 1,
                R_BRACE => open -= 1,
                _ => {}
            }
            tokens.push(token);
        }
        self.relex_budget = self.relex_budget.saturating_sub(lexer.pos() - self.offset);
        let is_sequence = Self::build_brace_scan(&tokens)
            .first()
            .is_some_and(|scan| scan.delimiter == PIPE);
        if is_sequence {
            self.relex_as_text(self.mode.clone());
        }
        is_sequence
    }

    /// Whether the rest of this `{…}` has a `"` that can't open a string,
    /// because it comes after a value or because no `"` closes it.
    fn quote_cannot_be_string(&self) -> bool {
        let mut mode = self.mode.clone();
        let (mut braces, mut parens) = (0u32, 0u32);
        let mut previous = L_BRACE;
        for token in self.rest() {
            // `and` and the like aren't a value, so a string can follow.
            let kind = token.lexed;
            if kind.is_trivia() {
                continue;
            }
            match kind {
                NEWLINE => return mode.in_string(),
                R_BRACE if braces == 0 => return false,
                R_BRACE => braces -= 1,
                L_BRACE => braces += 1,
                _ if braces > 0 => {}
                L_PAREN => parens += 1,
                R_PAREN => parens = parens.saturating_sub(1),
                QUOTE if mode.quote_opens_string() => {
                    let after_value = matches!(
                        previous,
                        IDENT | INTEGER | FLOAT | KW_TRUE | KW_FALSE | R_PAREN | QUOTE
                    );
                    if after_value || (previous == COMMA && parens == 0) {
                        return true;
                    }
                }
                _ => {}
            }
            mode.advance(kind);
            previous = kind;
        }
        mode.in_string()
    }

    /// Bump the current token, which every call site's own dispatch has
    /// already checked (via `nth`) to be `kind`.
    ///
    /// That check can be invalidated by trivia a caller forgot to flush
    /// with `skip_ws()` before dispatching: `nth`/`current` skip trivia for
    /// lookahead, but `self.pos` — and so this raw `bump()` — does not move
    /// until something actually consumes it. A mismatch here is therefore a
    /// parser bug, not a property of the input, but malformed/adversarial
    /// input must never turn a parser bug into a panic. Degrade to a parse
    /// error and still consume one token, preserving the forward-progress
    /// invariant every caller relies on (no `bump_assert` call site may
    /// become a stuck point that only the top-level `source_file` recovery
    /// loop can un-stick).
    fn bump_assert(&mut self, kind: SyntaxKind) {
        if self.nth_raw(0) != kind {
            self.error(format!("expected {kind:?}"));
        }
        self.bump();
    }

    /// If the current non-trivia token matches `kind`, eat trivia then bump it.
    /// Returns `true` if consumed.
    fn eat(&mut self, kind: SyntaxKind) -> bool {
        if self.current() == kind {
            self.skip_ws();
            self.bump();
            true
        } else {
            false
        }
    }

    /// Expect the current non-trivia token to be `kind`. If it is, eat trivia
    /// and bump. Otherwise, emit an error.
    fn expect(&mut self, kind: SyntaxKind) {
        if !self.eat(kind) {
            self.error(format!("expected {kind:?}"));
        }
    }

    /// Returns `true` if the current non-trivia token is `IDENT` or a keyword.
    ///
    /// Ink keywords are contextual — they may appear as identifiers in some
    /// positions (e.g. list member names like `or`, `and`, `not`).
    fn at_ident_or_keyword(&self) -> bool {
        self.current() == IDENT || self.current().is_keyword()
    }

    /// If the current non-trivia token is `IDENT` or a keyword, eat trivia
    /// then bump it. Returns `true` if consumed.
    fn eat_ident_or_keyword(&mut self) -> bool {
        if self.at_ident_or_keyword() {
            self.skip_ws();
            self.bump();
            true
        } else {
            false
        }
    }

    /// Expect the current non-trivia token to be `IDENT` or a keyword.
    /// If not, emit an error.
    fn expect_ident_or_keyword(&mut self) {
        if !self.eat_ident_or_keyword() {
            self.error("expected IDENT".into());
        }
    }

    /// Consume all trivia (`WHITESPACE`, `LINE_COMMENT`, `BLOCK_COMMENT`).
    fn skip_ws(&mut self) {
        while self.nth_raw(0).is_trivia() {
            self.bump();
        }
    }

    /// Consume a run of comment tokens (`LINE_COMMENT`, `BLOCK_COMMENT`) at
    /// the raw position, WITHOUT consuming adjacent `WHITESPACE`.
    ///
    /// Used by `content::mixed_content`'s zero-progress recovery: a mid-line
    /// comment is elided from the output, but the whitespace touching it on
    /// either side is real content that must survive so the surrounding
    /// `TEXT` runs fold back together correctly. Unlike `skip_ws` (which
    /// treats `WHITESPACE` and comments as one contiguous trivia blob and
    /// would swallow that whitespace too), this stops the instant it sees
    /// anything that isn't a comment token — including `WHITESPACE` — so a
    /// caller can retry `text_content` and pick that whitespace back up as
    /// ordinary text. Confirmed against inklecate's own output: the
    /// `astrochili__narrator` corpus's `Before comment ... /* A comment */
    /// ... and after.` compiles to `Before comment ...  ... and after.`
    /// (the double space from both sides' whitespace surviving, only the
    /// comment span itself removed) — see
    /// `tests/tests_github/astrochili__narrator/test/units/comments.ink.json`.
    fn skip_comment_tokens(&mut self) {
        while matches!(self.nth_raw(0), LINE_COMMENT | BLOCK_COMMENT) {
            self.bump();
        }
    }

    /// Consume the comments at the raw position if a space follows them, so
    /// that the space can be read as text. ink takes comments out before it
    /// reads a line, so `{n}/* c */ -> k` is the same as `{n} -> k`.
    fn skip_comments_before_space(&mut self) {
        let mut comments = 0;
        while matches!(self.nth_raw(comments), LINE_COMMENT | BLOCK_COMMENT) {
            comments += 1;
        }
        if comments > 0 && self.nth_raw(comments) == SyntaxKind::WHITESPACE {
            self.skip_comment_tokens();
        }
    }

    // ── Nodes ───────────────────────────────────────────────────

    /// Start a new CST node.
    fn start_node(&mut self, kind: SyntaxKind) {
        self.builder.start_node(rowan::SyntaxKind(kind as u16));
    }

    /// Start a new CST node at a previously saved checkpoint.
    fn start_node_at(&mut self, checkpoint: rowan::Checkpoint, kind: SyntaxKind) {
        self.builder
            .start_node_at(checkpoint, rowan::SyntaxKind(kind as u16));
    }

    /// Finish the current CST node.
    fn finish_node(&mut self) {
        self.builder.finish_node();
    }

    /// Save the current position as a checkpoint for `start_node_at`.
    fn checkpoint(&self) -> rowan::Checkpoint {
        self.builder.checkpoint()
    }

    // ── Errors ──────────────────────────────────────────────────

    /// Record a parse error at the current position.
    fn error(&mut self, message: String) {
        let token = self.tokens.last().map_or("", |token| token.text);
        self.error_at(self.offset, token, message);
    }

    /// Record a parse error at `token`, which starts at `offset`.
    fn error_at(&mut self, offset: usize, token: &str, message: String) {
        let start = rowan::TextSize::from(u32::try_from(offset).unwrap_or(u32::MAX));
        self.errors.push(ParseError {
            message,
            range: rowan::TextRange::at(start, rowan::TextSize::of(token)),
        });
    }

    /// Wrap the current token in an `ERROR` node and advance.
    ///
    /// Used by grammar rules that need to recover from unexpected tokens
    /// without losing the rest of the input.
    fn error_recover(&mut self, message: &str) {
        self.error(message.to_owned());
        self.start_node(ERROR);
        self.bump();
        self.finish_node();
    }
}

#[cfg(test)]
mod tests;
