//! Which brackets and quotes close themselves as they are typed (decision
//! log 2026-11-28, "Brackets and quotes auto-close in code, not in prose"),
//! and the rest of the `brink` language's editing rules the kit reads: its
//! line comment token, for Line: Toggle Comment (`cmd-/`).
//!
//! Two halves, the way Zed splits it. Each brink editor answers the kit's
//! "what is at the caret?" with a named scope from
//! [`brink_gpui_model::scope`] (`prose`, `choice`, `string`, `comment`, or
//! code); and the `brink` language's pairing rules list, per pair, the
//! scopes it stays off in. The rules follow the "Auto-close brackets and
//! quotes" setting, and the kit reads them on every edit, so a change
//! applies to every open editor at once.

use std::rc::Rc;

use brink_db::Language;
use brink_gpui_model::scope::{Scope, scope_at};
use brink_gpui_shell::settings::{AppSettings, AutoClose};
use gpui::App;
use gpui_component::input::language_config::LanguageConfig;
use gpui_component::input::{
    AutoClosingPair, EditorState, Rope, SyntaxContext, SyntaxContextProvider,
};

/// Install the pairing rules for the current setting, and keep them in step
/// with it. Once, at startup, after the settings are loaded.
pub fn install(cx: &mut App) {
    let mut current = AppSettings::get(cx).auto_close;
    apply(current, cx);
    cx.observe_global::<AppSettings>(move |cx| {
        let next = AppSettings::get(cx).auto_close;
        if next != current {
            current = next;
            apply(next, cx);
        }
    })
    .detach();
}

/// Answer `state`'s syntax context from brink's own parse. `path` decides
/// the language, as it does for the highlighter's token cache.
pub fn attach(state: &mut EditorState, path: &str) {
    state.set_syntax_context_provider(Some(Rc::new(BrinkScopes {
        native: Language::of(path) == Language::Native,
    })));
}

fn apply(mode: AutoClose, cx: &mut App) {
    gpui_component::input::set_language_config(crate::document::BRINK, rules(mode), cx);
}

/// The `brink` language's editing rules: its pairs under `mode`, and `//`
/// for toggling comments (both surfaces' line comment).
fn rules(mode: AutoClose) -> LanguageConfig {
    pairs(mode).line_comment("//")
}

/// The `brink` language's pairing rules under `mode`.
fn pairs(mode: AutoClose) -> LanguageConfig {
    match mode {
        // The kit's own: every pair, outside strings and comments.
        AutoClose::Everywhere => LanguageConfig::default(),
        AutoClose::Off => LanguageConfig::default().auto_closing_pairs([]),
        AutoClose::InCode => {
            let prose = SyntaxContext::named(Scope::Prose.name());
            let choice = SyntaxContext::named(Scope::Choice.name());
            let off_in = |extra: &[&SyntaxContext]| {
                [SyntaxContext::STRING, SyntaxContext::COMMENT]
                    .into_iter()
                    .chain(extra.iter().map(|&s| s.clone()))
                    .collect::<Vec<_>>()
            };
            LanguageConfig::default().auto_closing_pairs([
                // Inline logic, which nearly always wants its brace.
                AutoClosingPair::new("{", "}").not_in(off_in(&[])),
                // A choice's bracketed part.
                AutoClosingPair::new("[", "]").not_in(off_in(&[&prose])),
                AutoClosingPair::new("(", ")").not_in(off_in(&[&prose, &choice])),
                AutoClosingPair::new("\"", "\"").not_in(off_in(&[&prose, &choice])),
                AutoClosingPair::new("'", "'").not_in(off_in(&[&prose, &choice])),
            ])
        }
    }
}

/// One editor's answer to "what kind of text is at this offset?".
struct BrinkScopes {
    native: bool,
}

impl SyntaxContextProvider for BrinkScopes {
    fn context_at(&self, text: &Rope, offset: usize) -> SyntaxContext {
        // The kit asks only on a pairable keystroke (and on skipping a
        // closer or backspacing a pair), so a copy of the text per question
        // is cheap next to typing, and keeps the answer from ever lagging it.
        let scope = scope_at(&text.to_string(), offset, self.native);
        match scope {
            Scope::Code => SyntaxContext::CODE,
            Scope::String => SyntaxContext::STRING,
            Scope::Comment => SyntaxContext::COMMENT,
            Scope::Prose | Scope::Choice => SyntaxContext::named(scope.name()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every scope a pair lists is one the provider can answer — a
    /// misspelt name would silently never match.
    #[test]
    fn the_rules_name_only_scopes_the_provider_answers() {
        let known: Vec<SyntaxContext> = [
            Scope::Code,
            Scope::String,
            Scope::Comment,
            Scope::Prose,
            Scope::Choice,
        ]
        .into_iter()
        .map(|s| SyntaxContext::named(s.name()))
        .collect();
        for mode in AutoClose::ALL {
            for pair in rules(mode).auto_closing_pairs.into_iter().flatten() {
                for scope in &pair.not_in {
                    assert!(known.contains(scope), "{mode:?}: {scope:?}");
                }
            }
        }
    }

    #[test]
    fn in_code_only_closes_braces_in_prose_and_brackets_in_choices() {
        let rules = rules(AutoClose::InCode);
        let pairs = rules.auto_closing_pairs.expect("explicit pairs");
        let closes_in = |open: &str, scope: Scope| {
            let pair = pairs
                .iter()
                .find(|p| p.open.as_ref() == open)
                .expect("pair");
            !pair.not_in.contains(&SyntaxContext::named(scope.name()))
        };
        for open in ["{", "[", "(", "\"", "'"] {
            assert!(closes_in(open, Scope::Code), "{open} closes in code");
            assert!(!closes_in(open, Scope::String), "{open} not in a string");
            assert!(!closes_in(open, Scope::Comment), "{open} not in a comment");
        }
        assert!(closes_in("{", Scope::Prose));
        assert!(closes_in("{", Scope::Choice));
        assert!(closes_in("[", Scope::Choice));
        for open in ["[", "(", "\"", "'"] {
            assert!(!closes_in(open, Scope::Prose), "{open} not in prose");
        }
        for open in ["(", "\"", "'"] {
            assert!(!closes_in(open, Scope::Choice), "{open} not in a choice");
        }
    }
}
