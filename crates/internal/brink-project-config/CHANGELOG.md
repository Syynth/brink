# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.0.19](https://github.com/Syynth/brink/compare/brink-project-config-v0.0.18...brink-project-config-v0.0.19) - 2027-01-02

### Fixed

- *(brink-analyzer)* two knots, stitches or labels with the same name are an error, and stories don't share names ([#3983](https://github.com/Syynth/brink/pull/3983))

### Other

- Delete the analysis of a part of a project

## [0.0.18](https://github.com/Syynth/brink/compare/brink-project-config-v0.0.17...brink-project-config-v0.0.18) - 2027-01-02

### Added

- format .brink files

### Fixed

- a setting removed from brink.toml stops applying

### Other

- The command line and bevy-brink open a project as a LiveProject
- *(db)* the project's settings live in brink-db
- make E063 an error instead of asking the typing policy
- bump the pinned toolchain to Rust 1.100.0
- gpui player: draw a [cast] speaker in the cast colour
- [cast], per-speaker colours for the Player
- [project] name, the project's display name
- host manifest: `[host] manifest` in brink.toml, collected into the Environment
- bump the pinned toolchain to Rust 1.99.0 ([#3620](https://github.com/Syynth/brink/pull/3620))

## [0.0.17](https://github.com/Syynth/brink/compare/brink-project-config-v0.0.16...brink-project-config-v0.0.17) - 2026-09-12

### Added

- *(project-config)* scalar readers, set_bool and the key list on ConfigDocument
- *(gpui)* brink.toml in the shared buffer, and Settings ▸ General over it
- *(brink-project-config,studio)* [fix] table, effective_fix_policy, Fix column
- project-declared dialogue dialect — brink.toml [dialogue], default none ([#3387](https://github.com/Syynth/brink/pull/3387))
- *(studio,editor,web)* prose dictionary lives in brink.toml, with a settings view
- *(config)* [prose] table in brink.toml — dialect and enable
- `[project] drafts` — declare deliberately-unfinished files ([#3145](https://github.com/Syynth/brink/pull/3145)) ([#3155](https://github.com/Syynth/brink/pull/3155))
- *(config)* `[project] indent` in brink.toml
- *(config)* a round-trip-preserving writer for brink.toml

## [0.0.15](https://github.com/Syynth/brink/compare/brink-project-config-v0.0.11...brink-project-config-v0.0.15) - 2026-08-23

### Added

- *(brink-project-config,brink-web,ink-editor,brink-studio,brink-desktop)* [project] entry precedence
- *(brink-ir)* split @[element(claims=…)] into @[convention(claims=…, order=N)]
- *(brink-analyzer)* validate `[project] elements` preset names against a closed set ([#1874](https://github.com/Syynth/brink/pull/1874))
- *(diagnostics)* add Info/Hint severity tier below Warning ([#1162](https://github.com/Syynth/brink/pull/1162))
- *(diagnostics)* brink.toml [lints] control plane — per-code severity + deny-warnings ([#1160](https://github.com/Syynth/brink/pull/1160))
- *(environment)* reify the compilation Environment + Project/SourceTree producer ([#1306](https://github.com/Syynth/brink/pull/1306))
- *(brink-project-config)* add SourceTree-based config discovery ([#1312](https://github.com/Syynth/brink/pull/1312))

### Fixed

- *(brink-project-config)* address PR review findings on #2180's rename sweep
- *(discovery)* directory-prune escape hatch + silent-skip diagnostic ([#1407](https://github.com/Syynth/brink/pull/1407))
- *(brink-project-config)* apply review findings on #1435 bounded-walk fix
- *(brink-project-config)* bound find_config for VCS-less trees, warn on skipped config, unify .git marker ([#1435](https://github.com/Syynth/brink/pull/1435))
- *(review #1480)* correct false test claims, cover NotATable, add warn-channel test
- *(brink-project-config)* thread brink.toml path/span into ConfigError itself ([#1384](https://github.com/Syynth/brink/pull/1384))
- *(brink-cli,brink-project-config,docs)* address PR #1432 review findings
- *(brink-project-config,brink-driver,brink-cli)* bound brink.toml walk-up at a workspace/git boundary
- *(brink-source-tree,brink-driver)* drop SourceTree::list's contradictory root param, guard discover_native against non-.brink keys
- *(brink-project-config)* find_config_in_tree must not propagate a probe read's non-NotFound error
- *(brink-analyzer)* validate [lints] codes against the real DiagnosticCode set

### Other

- rename [project] elements to [project] conventions with deprecated alias ([#2180](https://github.com/Syynth/brink/pull/2180))
- *(brink-ir/brink-analyzer/brink-db)* confine pattern-claiming handlers to the brink.toml-named conventions module ([#1844](https://github.com/Syynth/brink/pull/1844))
- *(brink-project-config)* document the #1425 workspace/git boundary
- *(brink-project-config)* drop dead root param, document SourceTree read/list asymmetry
- *(brink-source-tree,brink-project-config,brink-environment)* fix stale/incorrect PR #1378 review findings
- *(brink-project-config)* find_config_in_tree probes ancestors directly instead of walking the tree
