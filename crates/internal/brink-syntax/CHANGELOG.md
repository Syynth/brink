# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.0.19](https://github.com/Syynth/brink/compare/brink-syntax-v0.0.18...brink-syntax-v0.0.19) - 2027-01-02

### Fixed

- *(brink-syntax)* text after the name of a knot or stitch is an error, as in ink ([#3982](https://github.com/Syynth/brink/pull/3982))
- *(brink-syntax)* `-` and `+` right before a `=` start a gather and a choice ([#3966](https://github.com/Syynth/brink/pull/3966))
- *(brink-syntax)* a knot can start after a `-`, and `= 3` is text, as in ink ([#3966](https://github.com/Syynth/brink/pull/3966))

### Other

- *(brink-syntax)* satisfy clippy in the test for a header right after a dash

## [0.0.18](https://github.com/Syynth/brink/compare/brink-syntax-v0.0.17...brink-syntax-v0.0.18) - 2027-01-02

### Fixed

- *(syntax)* text left over after a declaration is an error
- *(syntax)* a block that is never closed is an error, at its {
- *(syntax)* a knot or stitch header ends the blocks left open above it
- *(ink)* a branch with only a space in it prints that space ([#3937](https://github.com/Syynth/brink/pull/3937))
- *(ink)* a space after a comment is text
- *(syntax)* a `TODO` with nothing after it is story text, as in ink ([#3911](https://github.com/Syynth/brink/pull/3911))
- *(syntax)* an error for anything left over on a `~` line ([#3911](https://github.com/Syynth/brink/pull/3911))
- *(syntax)* words such as `once`, `cycle` and `and` can be names in `.ink` ([#3911](https://github.com/Syynth/brink/pull/3911))
- *(syntax)* group mixed operators as ink does ([#3888](https://github.com/Syynth/brink/pull/3888))
- *(syntax)* an escaped space can end a line
- *(syntax)* an INCLUDE can stand in a knot or a block
- *(syntax)* run code that follows a gather dash
- *(syntax)* declarations inside blocks, and EXTERNAL inside a knot
- *(ir)* lower every divert at the end of a line
- *(syntax)* the last line can end in spaces or a comment
- *(syntax)* a LIST can go on over several lines
- *(syntax)* a list item's value can be negative, or come after its bracket
- *(syntax)* an ink branch's condition is an expression and a colon, as in ink
- *(syntax)* take any escaped character in an ink string as it is
- *(syntax)* keep the space before a divert in a branch
- *(ink)* read a tag after text in a multi-line block as a tag
- *(ink)* end a tag where ink does, and follow a divert after it
- *(ink)* drop the # from a tag that follows a value
- *(syntax)* keep text after a value in a branch of a block
- *(syntax)* let a backslash escape a character in a tag
- *(syntax)* treat a quote mark in ink text as an ordinary character
- *(syntax)* skip a comment before the next branch of a block
- keep the space next to a value in ink text
- *(syntax)* quoted text can have a `{…}` inside another one

### Other

- Merge remote-tracking branch 'origin/main' into claude/dazzling-bell-u8ycny
- rewrap three comments
- *(syntax)* a space alone is a branch's text ([#3937](https://github.com/Syynth/brink/pull/3937))
- separate workspaces work in a nested git worktree
- compile each crate's integration tests as one binary
- refresh the four stale fuzz-crate lockfiles
- whitespace around an inline construct inside a branch is text ([#2982](https://github.com/Syynth/brink/pull/2982))
- bump the pinned toolchain to Rust 1.99.0 ([#3620](https://github.com/Syynth/brink/pull/3620))

## [0.0.17](https://github.com/Syynth/brink/compare/brink-syntax-v0.0.16...brink-syntax-v0.0.17) - 2026-09-12

### Fixed

- *(brink-syntax)* apply cargo fmt to new author_warning tests
- *(brink-syntax)* gate branch TODO on line-start, stop at unmatched }
- *(brink-syntax)* recognize TODO lines inside conditional branches ([#3353](https://github.com/Syynth/brink/pull/3353))

## [0.0.16](https://github.com/Syynth/brink/compare/brink-syntax-v0.0.15...brink-syntax-v0.0.16) - 2026-08-25

### Added

- *(db)* per-knot segment road live for ink — 30ms keystroke down to 4.3ms ([#3084](https://github.com/Syynth/brink/pull/3084))
- *(syntax)* lexer-driven ink file segmenter (#3084 step 1)

## [0.0.15](https://github.com/Syynth/brink/compare/brink-syntax-v0.0.11...brink-syntax-v0.0.15) - 2026-08-23

### Added

- *(lang)* type-name conformance sweep — angle brackets + Uppercase non-primitives, Option<T>/Weighted<T> annotatable ([#1552](https://github.com/Syynth/brink/pull/1552))
- *(brink-ir)* widen hir::Stitch with return_type (issue #1509)
- *(NS-A5)* ranges as a real Value kind + the inhabited-range refinement ([#1111](https://github.com/Syynth/brink/pull/1111))
- *(NS-A6)* rng-as-cell — the RNG formalized, draws are writes, the rand verbs ([#1112](https://github.com/Syynth/brink/pull/1112))
- *(NS-A2)* effect-row extension — emits + tags + faults ([#1108](https://github.com/Syynth/brink/pull/1108))
- *(syntax)* await statement grammar — CST/AST for FlowFrame suspension (FS-2)
- *(compiler)* T1e-1 path-projection grammar + HIR + analyzer ([#831](https://github.com/Syynth/brink/pull/831))
- *(syntax)* IMPORT grammar — KW_IMPORT keyword, both statement forms
- *(syntax)* parse #fn(name, args…) function-value literals in expression position ([#699](https://github.com/Syynth/brink/pull/699))
- *(syntax,ir,analyzer)* TM-4b structs grammar + HIR + analyzer, diagnostics-only ([#665](https://github.com/Syynth/brink/pull/665))
- *(syntax,analyzer)* CONST declarations accept type annotations ([#641](https://github.com/Syynth/brink/pull/641))
- *(syntax)* TM-2 inline type annotation syntax — grammar/HIR/fmt/IDE, feeding signature() ([#618](https://github.com/Syynth/brink/pull/618))
- *(compiler)* T1b-1 superset grammar + HIR + dialect gate ([#569](https://github.com/Syynth/brink/pull/569))

### Fixed

- apply review findings — corpus evidence, corpus-regression framing, regression test
- *(brink-syntax,brink-analyzer,brink-ir,brink-ide)* address PR #2271 review findings
- *(brink-syntax)* swap panic! for expect in the new stitch-header test
- *(brink-analyzer,brink-syntax)* review findings for #1509 stitch return-type
- *(compiler)* reject direct calls through a computed fn-value callee instead of silently dropping them ([#869](https://github.com/Syynth/brink/pull/869))
- *(brink-syntax)* bump_assert degrades to a parse error instead of panicking
- *(brink-syntax)* accept Index base in field-assignment target grammar ([#674](https://github.com/Syynth/brink/pull/674))

### Other

- Address review: multiline_branch_body retry is dead code, pin honest tests
- Fix mid-line comment fragmenting inline-alternative branches ([#2976](https://github.com/Syynth/brink/pull/2976))
- Address review findings: honest divergence note, pin comment-before-bracket
- Fix mid-line comment fragmenting choice text ([#2960](https://github.com/Syynth/brink/pull/2960))
- Fix mid-line block comment fragmenting CONTENT_LINE ([#2366](https://github.com/Syynth/brink/pull/2366))
<!-- The two entries below are the commits that FIXED the stale grammar
     quotes; they name the old, wrong `INLINE_WS+` notation in order to
     describe removing it. The parser has exactly one whitespace primitive,
     `Parser::skip_ws`, which has always matched zero-or-more, so the
     notation now says `INLINE_WS*`. This note is what scripts/check-grammar-drift.mjs
     looks for — without it the guard reads these historical subjects as a
     live claim about current behaviour. -->

- fix stale INLINE_WS+ spec/mock quotes, pin fused IDENT text
- fix INLINE_WS+ notation-vs-code gap in declaration.rs + sibling in knot.rs
- fix stitch_header grammar comment and trust-hierarchy reachability
- promote 22 ignore'd doctests to no_run/text ([#1700](https://github.com/Syynth/brink/pull/1700))
- *(brink-syntax)* split inline/cst.rs test file by CST construct
- fmt, E052 fence doc, changeset, and exhaustive-match completion for await
- Merge remote-tracking branch 'origin/main' into train-pr
- origin/main into train-fix for PR #770
- M-2 clippy/fmt polish + @brink-lang/web changeset
- Merge origin/main into train-fix for PR #740
- *(brink-syntax)* seed the parser fuzz corpus with the T1b/T1c surface
- *(syntax)* fix stale at_struct_literal reference in at_struct_decl doc ([#665](https://github.com/Syynth/brink/pull/665))
- sweep converter mentions after pipeline retirement ([#544](https://github.com/Syynth/brink/pull/544))
- salsa into brink-db — query-memoized pipeline stages (phase 0 slice B) ([#515](https://github.com/Syynth/brink/pull/515))

## [0.0.10](https://github.com/Syynth/brink/compare/brink-syntax-v0.0.9...brink-syntax-v0.0.10) - 2026-07-10

### Other

- upgrade pinned Rust toolchain to 1.97.0
- Story::new takes Arc<Program>, not &Program

## [0.0.7](https://github.com/Syynth/brink/compare/brink-syntax-v0.0.6...brink-syntax-v0.0.7) - 2026-06-20

### Other

- welcoming README (playground/book links, overview, LLM-experiment disclaimer) ([#285](https://github.com/Syynth/brink/pull/285))

## [0.0.3](https://github.com/Syynth/brink/compare/brink-syntax-v0.0.2...brink-syntax-v0.0.3) - 2026-06-13

### Fixed

- *(syntax)* accept contextual keywords as EXTERNAL names and params ([#75](https://github.com/Syynth/brink/pull/75))
- *(compiler)* surface syntax errors + reject malformed inline conditionals (closes #44) ([#48](https://github.com/Syynth/brink/pull/48))

### Other

- *(release)* unblock release-plz — un-ignore committed files ([#169](https://github.com/Syynth/brink/pull/169))
