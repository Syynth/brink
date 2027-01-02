# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.0.18](https://github.com/Syynth/brink/compare/xliff2-v0.0.17...xliff2-v0.0.18) - 2027-01-02

### Other

- compile each crate's integration tests as one binary
- bump the pinned toolchain to Rust 1.100.0

## [0.0.15](https://github.com/Syynth/brink/compare/xliff2-v0.0.11...xliff2-v0.0.15) - 2026-08-23

### Fixed

- *(xliff2)* coalesce spliced text across the catch-all boundary
- *(xliff2)* stop read_inline_content dropping text in unrecognized elements
- *(xliff2)* extract CDATA meta values in metadata module

### Other

- sweep converter mentions after pipeline retirement ([#544](https://github.com/Syynth/brink/pull/544))

## [0.0.10](https://github.com/Syynth/brink/compare/xliff2-v0.0.9...xliff2-v0.0.10) - 2026-07-10

### Other

- Story::new takes Arc<Program>, not &Program

## [0.0.9](https://github.com/Syynth/brink/compare/xliff2-v0.0.7...xliff2-v0.0.9) - 2026-07-06

### Other

- *(deps)* quick-xml 0.37 → 0.39 + migrate xliff2 unescape API ([#350](https://github.com/Syynth/brink/pull/350))

## [0.0.7](https://github.com/Syynth/brink/compare/xliff2-v0.0.6...xliff2-v0.0.7) - 2026-06-20

### Other

- welcoming README (playground/book links, overview, LLM-experiment disclaimer) ([#285](https://github.com/Syynth/brink/pull/285))
