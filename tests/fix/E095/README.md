# E095 — `#@was` names the definition's own current name

`docs/autofix-spec.md` §9's first-wave `Safe` list: "E095 self-alias
`#@was` → delete". `#@was(town)` here names the file's own declared module
name (`#@module(town)`) — a self-alias that migrates nothing.

`crates/internal/brink-frontend-ink/src/structure/mod.rs`'s own doc: a
self-aliasing `#@was` is diagnosed and its payload is **never stored** —
`ModuleDecl.was` stays `None` for this occurrence, so no compiled artifact
(bytecode, alias table, exported line table) was ever built from *the
module's own* alias-table codegen from it. Deleting the stale tag is `Safe`
here by construction: nothing in that codegen path reads the value being
removed. (The flat `hir.was_directives` sweep still sees the occurrence and
feeds `dialect_gate`'s `E051`/`emit_native`'s unsupported-channel refusal —
deleting the tag only removes those, it doesn't hide a compiled-output
difference from `assert_safe_fix`.)

Each `#@was` line has one owner: the one right below `#@module` is the module's,
any other is the declaration's below it (#3477). So a line that is stale for its
owner is never a live rename for something else.

Same shape reaches `E095` on a knot, a top-level or nested stitch, and a
`VAR`/`CONST`/`LIST`/`EXTERNAL` declaration — see
`crates/internal/brink-ide/src/language_fix/stale_was.rs` for one
fixture per shape. This on-disk fixture
is the one `assert_safe_fix` (`brink_test_harness::fix`) actually compiles,
replays, and diffs.
