# Architecture of the brink toolchain

**Status: draft, to be walked through with the maintainer.** The diagrams and
tables describe the code as it is on 2026-12-31. Nothing here is a ruling;
"Open questions" lists what still needs one.

"Surface" means which of the two languages a file is written in: ink (`.ink`)
or native (`.brink`).

## 1. From source to a playing story

Each surface has its own parser and its own lowering. Both produce the same
HIR, and from there on there is one compiler.

```mermaid
flowchart LR
  ink[".ink"] --> syn["brink-syntax<br/>parse"]
  nat[".brink"] --> synn["brink-syntax-native<br/>parse"]
  syn --> li["brink-frontend-ink<br/>lower"]
  synn --> ln["brink-frontend-native<br/>lower"]
  li --> hir(["HIR"])
  ln --> hir
  hir --> an["brink-analyzer<br/>names, types, effects"]
  an --> lir["brink-ir lir::lower"]
  hir --> lir
  lir --> cg["brink-codegen-inkb"]
  cg --> sd(["StoryData<br/>.inkb"])
  sd --> opt["brink-opt<br/>optional"]
  opt --> rt["brink-runtime"]
  sd --> rt
```

`brink-db` runs all the steps up to `StoryData` as cached queries, so an edit
only repeats the work it affects. The compiler and the editors use the same
queries. What a frontend must produce is written down in
[`hir-admission-contract.md`](hir-admission-contract.md). The programs are
moving onto one way of loading and updating a project:
[`live-project-plan.md`](live-project-plan.md).

## 2. What depends on what

An arrow means "depends on". Dependencies that already follow from another
arrow are left out. Crates for tests and conversion are in the table only.

```mermaid
flowchart TD
  subgraph apps["Programs and integrations"]
    cli["brink-cli"]
    lsp["brink-lsp"]
    web["brink-web<br/>wasm"]
    gpui["brink-gpui<br/>native studio"]
    bevy["bevy-brink"]
  end
  subgraph tools["Editor and language tools"]
    ide["brink-ide"]
    ti["brink-tools-ink"]
    tn["brink-tools-native"]
    intl["brink-intl"]
    prose["brink-prose"]
  end
  subgraph drive["Running a compile"]
    comp["brink-compiler"]
    drv["brink-driver"]
    db["brink-db"]
    env["brink-environment"]
  end
  subgraph stages["Compiler steps"]
    an["brink-analyzer"]
    cg["brink-codegen-inkb"]
    si["brink-source-info"]
    fi["brink-frontend-ink"]
    fn["brink-frontend-native"]
    ir["brink-ir"]
    syn["brink-syntax"]
    synn["brink-syntax-native"]
  end
  subgraph base["Shared base"]
    cfg["brink-project-config"]
    st["brink-source-tree"]
    fm["brink-format"]
  end
  subgraph run["Playing"]
    rt["brink-runtime"]
    opt["brink-opt"]
  end
  cli --> ide & comp & intl & rt
  lsp --> ide
  web --> ide & comp & intl & rt
  gpui --> ide & intl & rt & prose
  bevy --> rt
  bevy -. optional .-> comp
  ide --> db & ti & tn
  comp --> drv --> db
  db --> env & cg & si & fi
  env --> an & cfg
  si --> fn & syn
  fi --> ir & syn
  fn --> ir & synn
  an --> ir
  cg --> ir
  ti --> fi
  tn --> synn & ir
  ir --> fm
  cfg --> st
  rt --> fm
  opt --> fm
  intl --> fm
```

On top of `brink-web` and the wasm build of `brink-prose` sit the TypeScript
packages:

```mermaid
flowchart TD
  desk["brink-desktop<br/>Tauri app"] --> studio["@brink-lang/studio"]
  studio --> ui["studio-ui, studio-shell,<br/>studio-store, ink-operations"]
  studio --> prose["brink-prose<br/>wasm"]
  ui --> ed["@brink-lang/editor"]
  ed --> w["@brink-lang/web"]
  w --> bw["brink-web<br/>wasm"]
```

## 3. Who is responsible for what

| Part | Responsible for | Knows the surface? |
|---|---|---|
| `brink-syntax` | Parsing `.ink`, without losing any text | is ink |
| `brink-syntax-native` | Parsing `.brink`, without losing any text | is native |
| `brink-frontend-ink` | `.ink` syntax to HIR | is ink |
| `brink-frontend-native` | `.brink` syntax to HIR, and HIR to `.brink` text | is native |
| `brink-ir` | HIR, symbols, LIR, and HIR to LIR | no |
| `brink-source-info` | What the editor shows for each line and token | both |
| `brink-analyzer` | Names, types, effects and most diagnostics, over HIR | no: `brink-db` passes in which checks to run |
| `brink-codegen-inkb` | LIR to bytecode | no: `brink-db` passes in the label for debug info |
| `brink-format` | `StoryData` and the `.inkb` format: all that compiler and runtime share | no |
| `brink-runtime` | Playing a compiled story | no |
| `brink-opt` | Making a compiled story cheaper to run | no |
| `brink-db` | The open project (`LiveProject`): its files, saved and unsaved, and cached queries over them; picks the frontend for each file. Programs still load projects their own ways, and move to it one by one ([plan](live-project-plan.md)) | through file names |
| `brink-driver` | Finding files, collecting diagnostics | how files are found, through file names |
| `brink-compiler` | Opening a project from disk or from a `SourceTree`, and one compile from start to finish | how files are found |
| `brink-environment` | The rules: what settings mean, which checks a file gets, what an `INCLUDE` path and a module name are; the standard library; everything a compile reads, as one value. It reads no files itself | decides it |
| `brink-project-config` | Reading and editing `brink.toml` | holds `dialect` |
| `brink-source-tree` | Listing and reading source files on any host | no |
| `brink-ide` | Editor questions: hover, completion, rename, fixes, moving things | each function for itself |
| `brink-tools-ink`, `brink-tools-native` | The text side of the editor tools, so far formatting | each is one language |
| `brink-intl`, `xliff2` | Translation files | no |
| `brink-prose` | Spelling and grammar | no |
| `brink-cli`, `brink-lsp`, `brink-web`, `brink-gpui` | Offering the above to people and programs | must check before some calls |
| `bevy-brink`, `bevy-brink-derive` | Playing stories in Bevy | loads source files only as `.ink`; compiled stories from either |
| `brink-respell` | Rewriting `.ink` as `.brink` | ink in, native out |
| `brink-gen`, `brink-test-harness` | Generated stories, corpus and oracle tests | both |

## 4. Where the shape breaks down

- **The TypeScript packages look at file names themselves** to tell which surface
  a file is. In Rust, only `brink_source_tree::Language` does. #3859
- **`brink-ide` treats ink as the default.** Functions that parse text as ink
  accept `.brink` text too. #3860; symptoms: #3852, #3856.
- **The `.brink` formatter only indents.** Spacing inside lines and blank lines
  are #1730.
- **`bevy-brink` can load `.ink` source files but not `.brink`.** Its source
  loader registers only the `ink` extension.
- **A documented rule only partly holds.** The book's *Crate Layout* and
  *Architecture* pages say `brink-lsp` doesn't depend on the compiler. It doesn't
  depend on `brink-compiler`, but `brink-db` depends on `brink-codegen-inkb`.
- **The book describes the ink half.** *Compilation Pipeline*
  starts from `.ink` files.

The rule that `brink-runtime` depends only on `brink-format` does hold.

## 5. Open questions

1. **Surface:** ruled on 2026-12-31: shared passes after HIR can't know it (see
   the decision log). It holds, and `scripts/check-layers.mjs` keeps
   it that way.
2. **Formatter:** one in each tools crate, called through one function in
   `brink-ide` ([`editor-tools-plan.md`](editor-tools-plan.md)).
3. **Editors and the compiler:** should `brink-ide` stop depending on codegen,
   or is the documented rule out of date?
4. **Frontends:** separate crates, done as
   [`frontend-split-plan.md`](frontend-split-plan.md) describes. (#3861)
5. **Mixed projects:** may one project contain both `.ink` and `.brink` files?
   If so, which rules do checks over the whole project use? (#3859)
