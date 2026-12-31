# Plan: move the two frontends out of the shared compiler

**Status: approved on 2026-12-31.** It carries out the ruling "Shared
compiler passes can't know which language they are looking at" (decision log,
2026-12-31). Issues: #3859 and #3861.

## Target

```mermaid
flowchart TD
  db["brink-db<br/>picks frontend and checks for each file"]
  db --> fi["brink-frontend-ink<br/>new"]
  db --> fn["brink-frontend-native<br/>new"]
  db --> si["brink-source-info<br/>new"]
  db --> an["brink-analyzer"]
  db --> cg["brink-codegen-inkb"]
  db --> cfg["brink-project-config"]
  si --> fn
  si --> syn
  fi --> syn["brink-syntax"]
  fn --> synn["brink-syntax-native"]
  fi --> ir["brink-ir<br/>HIR, symbols, LIR"]
  fn --> ir
  an --> ir
  cg --> ir
```

| Crate | Holds |
|---|---|
| `brink-ir` | HIR, symbols, LIR. No parser. |
| `brink-frontend-ink` | `hir::lower`, `ink_provenance` |
| `brink-frontend-native` | `hir::lower_native`, `emit_native` |
| `brink-source-info` | `semantic_tokens`, `line_context`, `classify`, `explain`, `trivia` |

`brink-source-info` can't be part of `brink-ide`: `brink-db` uses it, and
`brink-ide` depends on `brink-db`.

**What this enforces.** `brink-ir`, `brink-analyzer` and `brink-codegen-inkb`
can't name a parser, a frontend or `Dialect`, because they don't depend on the
crates that define them. A CI check keeps it that way by failing if one of those
crates appears among their dependencies. What no tool can catch is a new `bool`
that secretly means "native"; that stays a matter for review.

## What a trial showed

I did the split in a throwaway copy until the library code compiled:

- `brink-ir` built without either parser. Nothing in it had to be rewritten.
- `brink-analyzer` and `brink-codegen-inkb` built on it unchanged.
- The new crates needed a few private items made public (`types`, `integer`,
  `doc_block`, `line_index` and six functions or constants), and one method on
  a shared type turned into a trait.
- Five helpers that native lowering borrows from ink lowering (`spring` and its
  neighbours) moved into `brink-ir`. They work on HIR, not on ink.

The trial didn't cover the tests, `brink-db` or anything above it, or steps 1 to
5. The language flag was still there.

## Steps

Each step is one PR and leaves `main` in a good state, so we can stop after any
of them.

### 1. One place decides which checks run

*Done.* `checks_for` in `brink-analyzer` turns a rule set and the settings into
`Checks`, and `file_checks` in `brink-db` picks the rule set from a file's path.
`checks_for` stays next to `AnalysisOptions` until step 5 moves both, because the
analyzer's own tests need it too and a second copy would drift.

The analyzer gets a `Checks` struct with a switch per group of checks. A function
in `brink-db` fills it for each file. `Checks` has no defaults, so a new switch
doesn't compile until every rule set gives it a value.

The table as it is after step 2. Step 1 reproduced what the code did before, where
the last four native cells depended on `dialect` and `types`:

| Switch | Strict ink | Extended ink | Native |
|---|---|---|---|
| Reject brink extensions (`E051`) | on | off | off |
| Annotation contents (`E061`) | off | on | on |
| Struct and map literals (`E084`, `E106`, `E138`, `E188`) | off | on | on |
| Same name in two modules is allowed | off | on | on |
| `#fn` and `ref` creation (`E079`–`E081`, `E097`) | off | on | off |
| Reserved names (`E113`) | off | on | on |
| Effects (`E102`, `E103`, `E105`, `E108`, `E109`, `E119`) | off | on | on |
| Strict types | error (`E064`) | on, can be turned off | on |

*Behaviour:* unchanged for projects in one language. In the editor, a project
with both languages changes: today one `.ink` file switches whole-project checks
to the ink rules for every file. `brink compile` only looks at the files its
entry needs, so it isn't affected.

*Proof:* `checks_per_rule_set.rs` in `brink-db` records what one example per group
reports under each `dialect` and `types` setting. The test stories alone aren't
enough: they never report 11 of the codes in this table. For the stories and the
examples in `docs/`, every diagnostic was compared before and after by hand.

### 2. Turn on what is ruled for `.brink`

*Done.* Strict types always (#3847), plus the effect checks (#2099) and reserved
names (#2155), all ruled. `#fn` and `ref` arguments can't be written in `.brink`, so
that switch is off. `types` stops applying to `.brink` files, like `dialect`, so `E137` is removed
(#3867). `E063` is always an error, so working out a diagnostic's severity no longer
needs the project's typing setting.

*Behaviour:* changes. 7 of the 29 stories in `tests/tier1-native` stop compiling
and are fixed in the same PR. Turning on all of them breaks the same 7.

### 3. The frontend records what a bare function name means

*Done.* `hir::Path` has a field that says what the name means if it turns out to be a
function: its value (native) or its visit count (ink). `crosses_module_wall` on
the same type is the precedent. Inference, signatures, the comparator check,
`fn_values` and LIR lowering read the field and stop asking for the language.

*Behaviour:* unchanged. This touches LIR, so the oracle ratchet must not move.

### 4. Error wording is passed in

*Done.* `temp_dominance` and `knot_temp_from_stitch` chose between "knot" and "flow",
and "temp" and "let". They get the words from the caller, in `Checks`.

*Behaviour:* unchanged.

### 5. Take the language away from the shared crates

*Done.*

- `HirFile.native` is gone.
- `AnalysisOptions`, the lint policy and the table that turns settings into
  checks are in `brink-db`. The analyzer gets `Checks` for each file and
  `HostChecks` for the project.
- The analyzer no longer depends on `brink-project-config` or on a parser. This
  step had a fourth new crate, `brink-lints`, for the lint types the analyzer
  shares with the settings. The analyzer turned out not to use them, so there is
  no need for it.
- `brink-db` alone works out which file `[project] conventions` names.
- Codegen gets each file's `FileSurface` for debug info instead of reading the
  file extension. The label stays in the format because the debugger shows it.
- `scripts/check-layers.mjs` fails in CI if the analyzer or codegen depends on a
  parser, on `brink-project-config` or on `brink-db`.

*Behaviour:* unchanged, except that `brink-lsp` now understands an absolute path
in `[project] conventions`. The ruling now holds for the analyzer and codegen,
and step 7 completes it for `brink-ir`.

### 6. Move editor code into `brink-source-info`

This comes before the frontends because `classify` calls native lowering. Its 68
tests move with it.

### 7. Move the frontends

Both new crates, `brink-ir` added to `scripts/check-layers.mjs`, and updates to
`hir-admission-contract.md`, `architecture.md` and the book. 77 tests in the
`brink-ir` core run a frontend. They become integration tests of `brink-ir`,
which already tests against `brink-analyzer` that way.

*Behaviour of 6 and 7:* unchanged. We run the editor benchmark before and after,
because calls between crates can be slower.

## What needs you

- **Publishing three new crates.** They sit under published crates, so they have
  to be published too, and crates.io needs a person to publish each one the first
  time (`docs/releasing.md`). Until then CI's `publishable` job fails, and merging
  anyway would block every release. That is one crate in step 6 and two in
  step 7.
- **Rulings for step 2:** effect checks and reserved names for `.brink`.
- **Timing.** Three open PRs edit the same files: #3863, #3585 and #3586. They
  should land before step 1, or be updated after it.

## Not in this plan

- Making editor features work on `.brink` (#3860) and the native formatter
  (#3858). Step 7 gives them a clear place to live.
- Splitting HIR from LIR, or `brink-db` into project assembly and caching. Both
  become easier afterwards. `brink-db` will know both languages and hold more
  than it does today, so it is the next candidate.
- Putting each frontend into its parser's crate. That saves two crates, but then
  everything that only needs a parser would also pull in the IR.
