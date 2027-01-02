# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.0.19](https://github.com/Syynth/brink/compare/brink-frontend-ink-v0.0.18...brink-frontend-ink-v0.0.19) - 2027-01-02

### Fixed

- *(brink-runtime)* choices and strings keep their spaces, and a printed line joins them (#3985, #3769)
- *(brink-runtime)* a line has no tag for a `#` with nothing after it ([#3977](https://github.com/Syynth/brink/pull/3977))

## [0.0.18](https://github.com/Syynth/brink/compare/brink-frontend-ink-v0.0.17...brink-frontend-ink-v0.0.18) - 2027-01-02

### Added

- warn about a multi-line block inside an ink tag (E204)

### Fixed

- *(ink)* an empty branch of a sequence has no line break
- *(ink)* keep a block of conditions in choice text
- *(ink)* each branch of a block in choice text starts on a new line ([#3924](https://github.com/Syynth/brink/pull/3924))
- only a space or a tab is spacing in a story's text
- *(ink)* an INCLUDE of a .brink file is an error, E201 ([#3864](https://github.com/Syynth/brink/pull/3864))

### Other

- Merge remote-tracking branch 'origin/main' into claude/warn-block-inside-a-tag-17988622229317
- Merge remote-tracking branch 'origin/main' into claude/dazzling-bell-u8ycny
- Merge branch 'claude/ink-layout' into claude/ink-shuffle-seeds
- Merge remote-tracking branch 'origin/main' into claude/ink-layout
