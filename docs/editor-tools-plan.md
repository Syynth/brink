# Plan: editor tools that work in both languages

**Status: approved on 2027-01-01.** It follows
[`frontend-split-plan.md`](frontend-split-plan.md), which did the same for the
compiler. Issues: #3859, #3860, #3856, #3858.

## Goal

A tool that means the same thing in `.ink` and `.brink` is written once. What
differs is in one place per language, and leaving it out doesn't compile.

## The line

HIR says what a file means: what is declared, what refers to what, and where. It
doesn't keep spelling, layout or ordinary `//` comments. The syntax tree has all of
that, for one language. So there are three kinds of tool:

| Kind | Examples | Where it lives |
|---|---|---|
| Needs only the meaning | rename, go to definition, folding, story graph | `brink-ide`, once |
| Needs only the text | formatting; ink's `INCLUDE` and `#@…` directives | per language |
| Needs both | extract, move, promote, delete, most quick fixes | `brink-ide` decides and checks, the language reads and writes the text |

The third kind must not become "per language". Its decisions would be written
twice and drift apart.

Today 37 of the 59 files in `brink-ide` use no parser and no frontend. 14 use
only ink's, 7 use both, and 1 uses only `.brink`'s.

## Target

```mermaid
flowchart TD
  apps["brink-cli, brink-lsp, brink-web, brink-gpui"] --> ide["brink-ide<br/>decides and checks"]
  ide --> ti["brink-tools-ink<br/>new, takes over brink-fmt"]
  ide --> tn["brink-tools-native<br/>new"]
  ide --> db["brink-db"]
  ti --> fi["brink-frontend-ink"]
  ti --> syn["brink-syntax"]
  tn --> synn["brink-syntax-native"]
  ti --> ir["brink-ir<br/>defines what a language provides"]
  tn --> ir
```

- `brink-ir` defines a trait, working name `SourceTools`, as it already does for
  `ProvenanceResolver`. Each tools crate implements it.
- One file in `brink-ide` picks the implementation for a source file. Nothing else
  there asks which language it is.
- The tools crates aren't part of the frontends, because the compiler depends on
  those and would carry editor code into every build.

**What a language provides**, as far as I can tell now:

| Read | Write |
|---|---|
| where a declaration starts and ends, with its docs and annotations | a declaration, from its kind, name and body |
| the calls in a range, and where their arguments are | a call to a declaration |
| the directive or annotation at a position | a formatted file |

**What this enforces.** `brink-ide` can't name a parser or a frontend, because it
doesn't depend on one. `scripts/check-layers.mjs` keeps it that way. `IdeSession`
also stops handing out syntax trees, which is how `brink-web` and `brink-gpui` get
them today. Two things are left to review: a decision that slips into a tools
crate, and a new `if` on the language.

## Steps

Each step is a pull request and leaves everything working.

**1. One answer to "which language is this file?"** *Done.*
`brink_source_tree::Language` is the only test of a path in the Rust crates.
`brink-driver`, `brink-cli` and `brink-gpui` had their own, and some minded upper
case. The TypeScript packages still look at file names themselves (#3859).

*Behaviour:* `.BRINK` is compiled as `.brink` (#3870).

**2. The two tools crates, and a `.brink` formatter.** *Done.* `brink-fmt` becomes
part of `brink-tools-ink`. The new formatter only changes indentation (#3858). The command
line and all three editors call one `format`, which covers both languages.

*Behaviour:* `brink fmt` and the editors' format command work on `.brink`.

**3. Calls and their arguments.** *Done.* Inlay hints, colour pickers and argument
widgets each looked for calls in a syntax tree, once per language: six versions of
one search. Now there is one per language, and both read the tree that `brink-db`
already has, as a type that belongs to neither language.

*Behaviour:* unchanged, except that the native studio shows colour pickers in
`.brink` files. It used to read those as ink.

**4. Extract to knot, extract to function.** *Done.* The first tool that writes.
What to lift, when to refuse, the edit and the breakage check are shared. A language
says what kind of body the lines are in, and writes the declaration and the call.
Fixes #3856.

*Behaviour:*

- In `.brink`, extract writes `flow name() { … }` or `fn name() { … }`.
- In both, it refuses what would silently change the story: part of a block, a
  `return`, a `break` without its loop, and choices without what belongs to them.
- Lines that end with a divert are reached with `-> name`, not a tunnel.
- The breakage check behind every structural tool also reports syntax errors.

**5. Delete, reorder, sort, move, promote, demote.** *Done.* What a file declares and
what refers to it comes from the HIR, so the order, the refusals and the changed
references are decided once. A language adds two things for all six tools together:
which text belongs to a declaration (`region`), and that text rewritten for another
level (`relevel`). Fixes #3904, #2720 and #2694.

*Behaviour:*

- These work in `.brink`.
- Docs (`///`) and annotations above a declaration travel with it. So does its indent.
- A function can't be demoted or have something moved into it, and `flow main()`
  can't be demoted. Each of these used to give a broken or empty story.
- References inside a moved stitch are updated too, and a tool refuses if a
  reference would silently go somewhere else.

**6. Quick fixes.** *Done.* Fixes for ink-only problems (`#@…` tags, a bare `~`)
moved to `brink-tools-ink` whole, where they use `brink-frontend-ink`'s reading of
directives instead of copies of it. The others decide from the HIR in `brink-ide`. A
language says where the arguments of something are (`arguments`) and how to write an
import (`import`), and solves its own problems (`fix`).

*Behaviour:* more `.brink` fixes come later, one at a time. Until then, the same ones
are offered, except:

- Extra arguments of `call(f, …)` and `bind(f, …)` can be removed in `.brink` too.
  Nothing in that fix was about ink.
- `x += f(1, 2)` no longer gets a fix for its extra argument. It changed the result.
- A call in parentheses does get that fix.

**7. Close the door.** *Done.* `brink-ide` has no parser or frontend, and
`scripts/check-layers.mjs` checks that. What was left takes three entries: what is
being typed (`typing`), another kind of line (`convert`), and the record of an old
name that a rename leaves (`record_name`). The HIR now says where the path of an
`INCLUDE` is. Nothing outside `brink-db` can ask it for a file parsed as the wrong
language: `ProjectDb::parse` and `parse_native` are private. Fixes #3907.

*Behaviour:* unchanged, except:

- "Convert line" is refused in `.brink`, also by the command line and the native
  studio. It wrote ink's markers there.
- `brink ide lines` reads a `.brink` file as `.brink`. It read it as ink.

## How we'd know it isn't working

After step 4, and again during step 5, look at what a language has to provide. If
each tool adds its own entry, the decisions are ending up on the wrong side. Then
stop and rethink, rather than move the rest.

Checked in step 5: six tools needed two entries.

Checked in step 7: a language provides 13 entries. Most serve several tools, but
`typing`, `convert` and `record_name` serve one each. They only read or write text,
and every decision around them is in `brink-ide`. A new tool that needs an entry of
its own is still a reason to stop and look.

## Decided with the plan

1. **Two brackets opened on one line** (`{? {`, a lambda inside a call): indent
   once.
2. **Lines after a scene heading:** same level as the heading. No bracket says where
   the scene ends.
3. **Formatting a `.brink` file with syntax errors:** leave the whole file alone.
   Counting brackets in a broken file guesses wrong.
4. **`brink-fmt` is published.** It moves into `brink-tools-ink` and is no
   longer published on its own. Nothing outside this repo is meant to use it directly (`docs/releasing.md`).

## To check along the way

- **Saved games (step 2).** Answered: a saved game can hold a lambda's internal
  name, which contains its position in the file. So formatting can make an old save
  lose a lambda, as any other edit above it already does.
- **Order (step 5).** Answered: in `.brink`, a flow never starts at a flow inside
  it, so order means nothing there. In ink a knot with no text of its own starts at
  its first stitch, so sorting its stitches can change the story, as it always could.

## What needs you

- After step 2, publishing `brink-tools-ink` and `brink-tools-native` by hand once,
  as with the frontends.

## Not in this plan

- More formatting rules for `.brink`: spacing inside lines, blank lines, slugs
  (#1730, #1718).
- Rewriting files by printing their HIR. It would delete ordinary comments. The
  HIR printer stays for converting ink to `.brink`.
- Whether a project may mix both languages (#3864).
- Splitting `brink-db`.
