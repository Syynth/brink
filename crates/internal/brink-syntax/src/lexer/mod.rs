mod ident;
mod punctuation;
#[cfg(test)]
mod tests;

use crate::SyntaxKind;
pub use ident::{classify_keyword, is_ident_char, is_ink_ident_codepoint, scan_ident};
pub use punctuation::lex_punctuation;

/// Lex `source` into a sequence of `(SyntaxKind, slice)` pairs.
///
/// Every byte of `source` appears in exactly one token (lossless).
/// The only mutable state is the [`Mode`]: a `"` opens a string, which lexes
/// as `STRING_TEXT`/`STRING_ESCAPE`/`QUOTE`/`L_BRACE`, and a `{` in it goes
/// back to code until its own `}`.
///
/// This takes every `"` to open a string, which is a guess: in a line of
/// text it is an ordinary character. Only the parser can tell, and it
/// lexes again from there with [`relex`].
pub fn lex(source: &str) -> Vec<(SyntaxKind, &str)> {
    Lexer::new(source).run()
}

/// Whether `kind` is a line end or a brace that isn't text. Call it for every
/// token in order: `escaped` is for it to know if a `\` came just before.
pub(crate) fn is_structure(kind: SyntaxKind, escaped: &mut bool) -> bool {
    let was_escaped = std::mem::replace(escaped, kind == SyntaxKind::BACKSLASH && !*escaped);
    match kind {
        SyntaxKind::NEWLINE => true,
        SyntaxKind::L_BRACE | SyntaxKind::R_BRACE => !was_escaped,
        _ => false,
    }
}

/// Whether it could matter for a brace or a line end in `source` which `"`s
/// open a string. `tokens` is what [`lex`] gives, where they all do.
///
/// Compares that with the other extreme: all of them are text, except after
/// a divert, whose arguments can have strings.
pub(crate) fn quotes_affect_structure(source: &str, tokens: &[(SyntaxKind, &str)]) -> bool {
    use SyntaxKind::{BACKSLASH, DIVERT, NEWLINE, THREAD, TUNNEL_ONWARDS};
    if !source.contains('"') {
        return false;
    }
    let mut end = 0;
    let mut escaped = false;
    let mut as_strings = tokens.iter().filter_map(|&(kind, text)| {
        end += text.len();
        is_structure(kind, &mut escaped).then_some((end, kind))
    });

    let mut lexer = Lexer::new(source);
    let mut escaped = false;
    let mut after_divert = false;
    let mut previous = NEWLINE;
    while lexer.pos < lexer.bytes.len() {
        let is_text =
            lexer.bytes[lexer.pos] == b'"' && lexer.mode.quote_opens_string() && !after_divert;
        lexer.step();
        if is_text {
            lexer.mode.0.pop();
            lexer.mode.enter_text();
        }
        let Some((kind, _)) = lexer.tokens.pop() else {
            break;
        };
        if is_structure(kind, &mut escaped) && as_strings.next() != Some((lexer.pos, kind)) {
            return true;
        }
        match kind {
            NEWLINE => after_divert = false,
            DIVERT | THREAD | TUNNEL_ONWARDS if previous != BACKSLASH => after_divert = true,
            _ => {}
        }
        previous = kind;
    }
    as_strings.next().is_some()
}

/// What the lexer is inside of, innermost last. Empty is plain code.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Mode(Vec<Frame>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frame {
    /// A string, up to its closing `"` or the end of the line.
    String,
    /// Text after a `"` that doesn't open a string: further `"`s don't
    /// either. Up to the end of the line, the `}` around it, or a divert,
    /// whose arguments can have strings.
    Text,
    /// A `{…}` in a string or text, with how many more `{` are open in it.
    Braces(u32),
}

impl Mode {
    /// Whether the next token is string content.
    pub(crate) fn in_string(&self) -> bool {
        self.0.last() == Some(&Frame::String)
    }

    /// Whether a `"` here would open a string.
    pub(crate) fn quote_opens_string(&self) -> bool {
        !matches!(self.0.last(), Some(Frame::String | Frame::Text))
    }

    pub(crate) fn enter_text(&mut self) {
        self.0.push(Frame::Text);
    }

    /// Move past one token.
    pub(crate) fn advance(&mut self, kind: SyntaxKind) {
        use SyntaxKind::{DIVERT, L_BRACE, NEWLINE, QUOTE, R_BRACE, THREAD, TUNNEL_ONWARDS};
        match (self.0.last_mut(), kind) {
            (Some(Frame::String), QUOTE | NEWLINE)
            | (Some(Frame::Text), NEWLINE | DIVERT | TUNNEL_ONWARDS | THREAD)
            | (Some(Frame::Braces(0)), R_BRACE) => {
                self.0.pop();
            }
            (Some(Frame::Text), R_BRACE) => {
                self.0.pop();
                self.advance(kind);
            }
            (Some(Frame::String | Frame::Text), L_BRACE) => self.0.push(Frame::Braces(0)),
            (Some(Frame::Braces(nested)), L_BRACE) => *nested += 1,
            (Some(Frame::Braces(nested)), R_BRACE) => *nested -= 1,
            (None | Some(Frame::Braces(_)), QUOTE) => self.0.push(Frame::String),
            _ => {}
        }
    }
}

/// Lexes `source` from `start`, one token at a time.
pub(crate) struct Relexer<'src>(Lexer<'src>);

/// Lex again from `start` in `mode`. The parser calls this when a `"` turns
/// out to be text, and stops once the new tokens agree with the old ones.
pub(crate) fn relex(source: &str, start: usize, mode: Mode) -> Relexer<'_> {
    let mut lexer = Lexer::new(source);
    lexer.pos = start;
    lexer.mode = mode;
    Relexer(lexer)
}

impl<'src> Relexer<'src> {
    /// Where the next token starts.
    pub(crate) fn pos(&self) -> usize {
        self.0.pos
    }

    pub(crate) fn mode(&self) -> &Mode {
        &self.0.mode
    }

    pub(crate) fn step(&mut self) {
        self.0.step();
    }

    /// The token before that.
    pub(crate) fn last(&self) -> Option<&(SyntaxKind, &'src str)> {
        self.0.tokens.last()
    }

    pub(crate) fn into_tokens(self) -> Vec<(SyntaxKind, &'src str)> {
        self.0.tokens
    }
}

struct Lexer<'src> {
    source: &'src str,
    bytes: &'src [u8],
    pos: usize,
    mode: Mode,
    tokens: Vec<(SyntaxKind, &'src str)>,
}

impl<'src> Lexer<'src> {
    fn new(source: &'src str) -> Self {
        Self {
            source,
            bytes: source.as_bytes(),
            pos: 0,
            mode: Mode::default(),
            tokens: Vec::new(),
        }
    }

    fn run(mut self) -> Vec<(SyntaxKind, &'src str)> {
        while self.pos < self.bytes.len() {
            self.step();
        }
        self.tokens
    }

    fn step(&mut self) {
        if self.mode.in_string() {
            self.lex_string_token();
        } else {
            self.lex_code_token();
        }
    }

    fn emit(&mut self, kind: SyntaxKind, start: usize) {
        self.mode.advance(kind);
        self.tokens.push((kind, &self.source[start..self.pos]));
    }

    // ── String-mode lexing ──────────────────────────────────────

    fn lex_string_token(&mut self) {
        let start = self.pos;
        let b = self.bytes[self.pos];

        // Closing quote — pop one level of string nesting
        if b == b'"' {
            self.pos += 1;
            self.emit(SyntaxKind::QUOTE, start);
            return;
        }

        // An escape: the backslash and any one character (#3814)
        if b == b'\\'
            && let Some(next) = self.source[self.pos + 1..].chars().next()
            && !matches!(next, '\n' | '\r')
        {
            self.pos += 1 + next.len_utf8();
            self.emit(SyntaxKind::STRING_ESCAPE, start);
            return;
        }

        // Opening brace — enter interpolation (push depth)
        if b == b'{' {
            self.pos += 1;
            self.emit(SyntaxKind::L_BRACE, start);
            return;
        }

        // Newline terminates an unterminated string
        if b == b'\n' || b == b'\r' {
            self.pos += 1;
            if b == b'\r' && self.pos < self.bytes.len() && self.bytes[self.pos] == b'\n' {
                self.pos += 1;
            }
            self.emit(SyntaxKind::NEWLINE, start);
            return;
        }

        // `STRING_TEXT`: run of non-special chars
        self.pos += 1;
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b'"' | b'\\' | b'{' | b'\n' | b'\r' => break,
                _ => self.pos += 1,
            }
        }
        self.emit(SyntaxKind::STRING_TEXT, start);
    }

    // ── Code-mode lexing ────────────────────────────────────────

    fn lex_code_token(&mut self) {
        let start = self.pos;
        let b = self.bytes[self.pos];

        // Newlines
        if b == b'\n' {
            self.pos += 1;
            self.emit(SyntaxKind::NEWLINE, start);
            return;
        }
        if b == b'\r' {
            self.pos += 1;
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b'\n' {
                self.pos += 1;
            }
            self.emit(SyntaxKind::NEWLINE, start);
            return;
        }

        // UTF-8 BOM (U+FEFF) — treat as whitespace trivia for lossless roundtrip.
        if b == 0xEF
            && self.pos + 2 < self.bytes.len()
            && self.bytes[self.pos + 1] == 0xBB
            && self.bytes[self.pos + 2] == 0xBF
        {
            self.pos += 3;
            self.emit(SyntaxKind::WHITESPACE, start);
            return;
        }

        // Whitespace (spaces + tabs only)
        if b == b' ' || b == b'\t' {
            self.pos += 1;
            while self.pos < self.bytes.len()
                && (self.bytes[self.pos] == b' ' || self.bytes[self.pos] == b'\t')
            {
                self.pos += 1;
            }
            self.emit(SyntaxKind::WHITESPACE, start);
            return;
        }

        // Comments (before punctuation, since `/` is also SLASH)
        if b == b'/'
            && let Some(kind) = self.try_lex_comment()
        {
            self.emit(kind, start);
            return;
        }

        // Multi-char punctuation (greedy, longest-first)
        if let Some((kind, advance)) = lex_punctuation(self.bytes, self.pos) {
            self.pos += advance;
            self.emit(kind, start);
            return;
        }

        // Digits — could be INTEGER, FLOAT, or digit-start IDENT
        if b.is_ascii_digit() {
            self.lex_number_or_ident();
            return;
        }

        // Identifiers (and keywords)
        if is_ident_char(self.bytes, self.pos) {
            let end = scan_ident(self.bytes, self.pos + char_len_utf8(self.bytes, self.pos));
            let text = &self.source[start..end];
            let kind = classify_keyword(text);
            self.pos = end;
            self.tokens.push((kind, text));
            return;
        }

        // Anything else is an error token (one char at a time)
        self.pos += char_len_utf8(self.bytes, self.pos);
        self.emit(SyntaxKind::ERROR_TOKEN, start);
    }

    /// Try to lex a comment starting at current position (which is `/`).
    /// Returns `Some(kind)` and advances `self.pos` if successful, `None` otherwise.
    fn try_lex_comment(&mut self) -> Option<SyntaxKind> {
        if self.pos + 1 >= self.bytes.len() {
            return None;
        }
        match self.bytes[self.pos + 1] {
            b'/' => {
                // Line comment — consume through end of line (not including newline)
                self.pos += 2;
                while self.pos < self.bytes.len()
                    && self.bytes[self.pos] != b'\n'
                    && self.bytes[self.pos] != b'\r'
                {
                    self.pos += 1;
                }
                Some(SyntaxKind::LINE_COMMENT)
            }
            b'*' => {
                // Block comment — consume through `*/`
                self.pos += 2;
                loop {
                    if self.pos + 1 < self.bytes.len()
                        && self.bytes[self.pos] == b'*'
                        && self.bytes[self.pos + 1] == b'/'
                    {
                        self.pos += 2;
                        break;
                    }
                    if self.pos >= self.bytes.len() {
                        break; // unterminated
                    }
                    self.pos += 1;
                }
                Some(SyntaxKind::BLOCK_COMMENT)
            }
            _ => None,
        }
    }

    /// Lex a sequence starting with a digit. Could be:
    /// - `INTEGER` (digits, NOT followed by an identifier character)
    /// - `FLOAT` (digits.digits, NOT followed by an identifier character)
    /// - digit-start `IDENT` (digits followed by an identifier character)
    fn lex_number_or_ident(&mut self) {
        let start = self.pos;

        // Consume leading digits
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }

        // Check for digit-start identifier: digits followed by an identifier character
        if self.pos < self.bytes.len() && is_ident_char(self.bytes, self.pos) {
            self.pos = scan_ident(self.bytes, self.pos + char_len_utf8(self.bytes, self.pos));
            self.emit(SyntaxKind::IDENT, start);
            return;
        }

        // Check for float: digits.digits (NOT followed by an identifier character)
        if self.pos < self.bytes.len()
            && self.bytes[self.pos] == b'.'
            && self.pos + 1 < self.bytes.len()
            && self.bytes[self.pos + 1].is_ascii_digit()
        {
            self.pos += 1; // skip the dot
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            // If followed by an identifier character, the whole thing is an ident
            if self.pos < self.bytes.len() && is_ident_char(self.bytes, self.pos) {
                self.pos = scan_ident(self.bytes, self.pos + char_len_utf8(self.bytes, self.pos));
                self.emit(SyntaxKind::IDENT, start);
                return;
            }
            self.emit(SyntaxKind::FLOAT, start);
            return;
        }

        // Plain integer
        self.emit(SyntaxKind::INTEGER, start);
    }
}

/// Length of the UTF-8 character starting at `pos` (1–4 bytes).
pub(crate) fn char_len_utf8(bytes: &[u8], pos: usize) -> usize {
    let b = bytes[pos];
    if b < 0x80 {
        1
    } else if b < 0xE0 {
        2
    } else if b < 0xF0 {
        3
    } else {
        4
    }
}
