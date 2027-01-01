use brink_ide::semantic_tokens::RawToken;
use tower_lsp::lsp_types::{
    SemanticToken, SemanticTokenModifier, SemanticTokenType, SemanticTokensLegend,
};

// ── Legend ──────────────────────────────────────────────────────────

pub fn legend() -> SemanticTokensLegend {
    let token_types: Vec<SemanticTokenType> = brink_ide::semantic_tokens::token_type_names()
        .iter()
        .map(|name| SemanticTokenType::new(name))
        .collect();

    let token_modifiers: Vec<SemanticTokenModifier> =
        brink_ide::semantic_tokens::token_modifier_names()
            .iter()
            .map(|name| SemanticTokenModifier::new(name))
            .collect();

    SemanticTokensLegend {
        token_types,
        token_modifiers,
    }
}

/// Tokens in the form the protocol has them: each relative to the one before it.
pub fn encode(tokens: &[RawToken]) -> Vec<SemanticToken> {
    brink_ide::semantic_tokens::delta_encode(tokens)
        .into_iter()
        .map(|d| SemanticToken {
            delta_line: d.delta_line,
            delta_start: d.delta_start,
            length: d.length,
            token_type: d.token_type,
            token_modifiers_bitset: d.token_modifiers,
        })
        .collect()
}
